// SPDX-License-Identifier: GPL-3.0-or-later
//! What the system policy allows for the VPN of panes, asked of the rights engine: `vpn.import`
//! and `vpn.start` on the profile's name, `vpn.endpoint` on the host of each peer.
//!
//! ```toml
//! [rights]
//! deny = ["vpn.*"]                                    # no VPN for panes
//! only = ["vpn.import=office", "vpn.start=office"]    # only this profile
//! only = ["vpn.endpoint=vpn.corp.example"]            # peers only at these hosts
//! ```

use crate::i18n::tr;
use crate::policy::Policy;

use super::{conf, Profile};

/// Why the policy refuses a profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Disabled,
    Profile,
    Endpoint,
}

impl Refusal {
    pub fn message(&self) -> &'static str {
        match self {
            Refusal::Disabled => tr("The system policy does not allow a VPN for panes."),
            Refusal::Profile => tr("The system policy does not allow this VPN profile."),
            Refusal::Endpoint => tr("The system policy does not allow a VPN peer of this profile."),
        }
    }
}

/// A VPN for panes is not switched off (`right`: `vpn.start` or `vpn.import`).
pub fn enabled(policy: &Policy, right: &str) -> bool {
    policy.may_ever(right)
}

/// Whether `profile` may be imported (`right` `vpn.import`) or started (`vpn.start`): its name
/// and the host of every peer.
pub fn check(policy: &Policy, right: &str, profile: &Profile) -> Result<(), Refusal> {
    if !enabled(policy, right) {
        return Err(Refusal::Disabled);
    }
    if !policy.allows(right, Some(&profile.name)) {
        return Err(Refusal::Profile);
    }
    let host_ok = |endpoint: &str| {
        conf::split_endpoint(endpoint)
            .is_some_and(|(host, _)| policy.allows("vpn.endpoint", Some(host)))
    };
    if !profile.peers.iter().all(|peer| host_ok(&peer.endpoint)) {
        return Err(Refusal::Endpoint);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(text: &str) -> Policy {
        let parsed = crate::policy::parse(&format!("version = 3\n[rights]\n{text}\n"));
        assert_eq!(parsed.broken, None);
        parsed.policy
    }

    fn profile(name: &str, endpoint: &str) -> Profile {
        let text = format!(
            "[Interface]\nPrivateKey = {}\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = {}\nAllowedIPs = 10.0.0.0/24\nEndpoint = {endpoint}\n",
            "YEocPqXJwRb83gvbnQeRNIJ1rNRXUKtnEbyNr7WJtmE=", "mDFMzkSBFzbtfndZjJtN9NbwImWgMhtCLkQMFOsjmgg="
        );
        let mut imported = conf::parse(&text).expect("a profile");
        imported.profile.name = name.to_owned();
        imported.profile.clone()
    }

    #[test]
    fn profiles_and_peer_hosts_are_resources() {
        let rules = policy(
            "only = [\"vpn.import=office\", \"vpn.start=office\", \"vpn.endpoint=vpn.corp.example\"]",
        );
        let office = profile("office", "vpn.corp.example:51820");
        assert_eq!(check(&rules, "vpn.start", &office), Ok(()));
        assert_eq!(check(&rules, "vpn.import", &office), Ok(()));
        assert_eq!(
            check(
                &rules,
                "vpn.start",
                &profile("home", "vpn.corp.example:51820")
            ),
            Err(Refusal::Profile)
        );
        assert_eq!(
            check(
                &rules,
                "vpn.start",
                &profile("office", "other.example:51820")
            ),
            Err(Refusal::Endpoint)
        );
    }

    #[test]
    fn off_means_off_and_nothing_means_open() {
        let office = profile("office", "vpn.corp.example:51820");
        assert_eq!(check(&Policy::unrestricted(), "vpn.start", &office), Ok(()));
        for rules in [policy("deny = [\"vpn.*\"]"), Policy::strictest()] {
            assert_eq!(check(&rules, "vpn.start", &office), Err(Refusal::Disabled));
            assert_eq!(check(&rules, "vpn.import", &office), Err(Refusal::Disabled));
        }
        for refusal in [Refusal::Disabled, Refusal::Profile, Refusal::Endpoint] {
            assert!(!refusal.message().is_empty());
        }
    }
}
