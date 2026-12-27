// SPDX-License-Identifier: GPL-3.0-or-later
//! The `[vpn]` table of the system policy: whether panes may have a VPN, and which profiles
//! and endpoints they may use.
//!
//! ```toml
//! [vpn]
//! enabled = true                       # false: no VPN for any pane, no import
//! profiles = ["office"]                # only profiles with these names
//! endpoints = ["vpn.corp.example"]     # only peers at these hosts (exact, any port)
//! ```
//!
//! A value Patina does not understand makes that setting as strict as possible (no VPN, or no
//! profile, or no endpoint), as for every table of the policy.

use crate::config::Value;
use crate::i18n::{fill, tr};

use super::{conf, Profile};

/// What the policy allows for the pane VPN.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VpnRules {
    pub enabled: bool,
    /// `None`: any profile name; `Some(list)`: only these (an empty list: none).
    pub profiles: Option<Vec<String>>,
    /// `None`: any endpoint; `Some(list)`: only peers at these hosts, compared without case.
    pub endpoints: Option<Vec<String>>,
}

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

impl VpnRules {
    pub fn unrestricted() -> Self {
        Self {
            enabled: true,
            profiles: None,
            endpoints: None,
        }
    }

    pub fn strictest() -> Self {
        Self {
            enabled: false,
            profiles: Some(Vec::new()),
            endpoints: Some(Vec::new()),
        }
    }

    /// Whether `profile` may be imported and started.
    pub fn check(&self, profile: &Profile) -> Result<(), Refusal> {
        if !self.enabled {
            return Err(Refusal::Disabled);
        }
        if let Some(names) = &self.profiles {
            if !names.contains(&profile.name) {
                return Err(Refusal::Profile);
            }
        }
        if let Some(hosts) = &self.endpoints {
            let allowed = |endpoint: &str| {
                conf::split_endpoint(endpoint)
                    .is_some_and(|(host, _)| hosts.iter().any(|h| h.eq_ignore_ascii_case(host)))
            };
            if !profile.peers.iter().all(|peer| allowed(&peer.endpoint)) {
                return Err(Refusal::Endpoint);
            }
        }
        Ok(())
    }

    pub(crate) fn apply(&mut self, key: &str, value: Value) -> bool {
        match (key, value) {
            ("enabled", Value::Bool(on)) => self.enabled = on,
            ("profiles", Value::Array(names)) if names.iter().all(|n| super::file::name_ok(n)) => {
                self.profiles = Some(names);
            }
            ("endpoints", Value::Array(hosts))
                if hosts
                    .iter()
                    .all(|h| conf::domain_ok(h) || h.parse::<std::net::IpAddr>().is_ok()) =>
            {
                self.endpoints = Some(hosts);
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn make_strictest(&mut self, key: &str) -> bool {
        match key {
            "enabled" => self.enabled = false,
            "profiles" => self.profiles = Some(Vec::new()),
            "endpoints" => self.endpoints = Some(Vec::new()),
            _ => return false,
        }
        true
    }

    /// The rows of the Policy page.
    pub fn summary(&self) -> Vec<(String, String)> {
        let list = |items: &Option<Vec<String>>, any: &str| match items {
            None => any.to_owned(),
            Some(items) if items.is_empty() => tr("None").to_owned(),
            Some(items) => fill(tr("Only these: {list}"), &[("list", &items.join(", "))]),
        };
        let mut rows = vec![(
            tr("VPN for panes").to_owned(),
            if self.enabled {
                tr("Allowed")
            } else {
                tr("Not allowed")
            }
            .to_owned(),
        )];
        if self.enabled {
            rows.push((
                tr("VPN profiles").to_owned(),
                list(&self.profiles, tr("Any profile")),
            ));
            rows.push((
                tr("VPN endpoints").to_owned(),
                list(&self.endpoints, tr("Any endpoint")),
            ));
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::parse;

    fn profile(name: &str, endpoint: &str) -> Profile {
        Profile {
            name: name.into(),
            peers: vec![super::super::Peer {
                public_key: String::new(),
                endpoint: endpoint.into(),
                allowed_ips: Vec::new(),
                keepalive: None,
                preshared: false,
            }],
            ..Profile::default()
        }
    }

    #[test]
    fn the_table_is_read_from_the_policy() {
        let parsed = parse(
            "[vpn]\nenabled = true\nprofiles = [\"office\"]\nendpoints = [\"VPN.corp.example\"]\n",
        );
        assert_eq!(parsed.problems, []);
        let rules = parsed.policy.vpn;
        assert_eq!(
            rules.check(&profile("office", "vpn.corp.example:51820")),
            Ok(())
        );
        assert_eq!(
            rules.check(&profile("lab", "vpn.corp.example:51820")),
            Err(Refusal::Profile)
        );
        assert_eq!(
            rules.check(&profile("office", "other.example:51820")),
            Err(Refusal::Endpoint)
        );
        assert_eq!(rules.summary().len(), 3);
        let off = parse("[vpn]\nenabled = false\n").policy.vpn;
        assert_eq!(off.check(&profile("office", "h:1")), Err(Refusal::Disabled));
        assert_eq!(off.summary().len(), 1);
        // A value that is not understood: that setting as strict as possible.
        let odd = parse("[vpn]\nprofiles = [\"a/b\"]\n").policy.vpn;
        assert_eq!(odd.profiles, Some(Vec::new()));
        assert!(odd.enabled);
        assert_eq!(VpnRules::unrestricted().check(&profile("x", "h:1")), Ok(()));
    }
}
