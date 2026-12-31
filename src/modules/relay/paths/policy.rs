// SPDX-License-Identifier: GPL-3.0-or-later
//! What the system policy allows for remote access, asked of the rights engine: remote access
//! at all, the relays it may use (`remote.relay.connect` on the relay's host and fingerprint) and
//! the direct path (`remote.direct`). The trust levels of paired devices are the devices' rules
//! (`remote/devices/policy.rs`).
//!
//! ```toml
//! [rights]
//! deny = ["remote.*", "share.*", "relay.*"]             # no remote access at all
//! only = ["remote.relay.connect=ab12:…", "remote.relay.connect=relay.corp.example"]
//! never = ["remote.relay.connect=relay.other.example"]  # never these
//! deny = ["remote.direct"]                              # forbid the direct path
//! [remote]
//! preset_relays = ["office=patina-relay://relay.corp.example:7443?mode=tls&fp=ab12…"]
//! ```
//!
//! The outer layer of every relay connection is always post-quantum.
//!
//! Preset relays appear in every user's relay list and cannot be edited or removed there; the
//! user still needs an access key for them (an invitation). Where `only` lists relays, the
//! hosts and fingerprints of the preset relays are added to the list when the policy is read.

use patina_rights::{Decision, Reason};

use crate::i18n::tr;
use crate::policy::Policy;

use super::relays::{Relay, RelayFingerprint};

/// The remote access part of a policy, as the paths ask it. Equal when the policies are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteRules {
    policy: Policy,
}

/// Why the policy refuses something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Disabled,
    Relay,
    Direct,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Refusal::Disabled => tr("The system policy does not allow remote access."),
            Refusal::Relay => tr("The system policy does not allow this relay."),
            Refusal::Direct => tr("The system policy does not allow the direct path."),
        }
    }
}

impl RemoteRules {
    /// The rules of `policy`.
    pub fn of(policy: &Policy) -> Self {
        Self {
            policy: policy.clone(),
        }
    }

    /// The rules of the policy in effect.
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

    /// Remote access is not switched off (relays or the direct path may be used).
    pub fn enabled(&self) -> bool {
        self.policy.may_ever("remote.relay.connect") || self.policy.may_ever("remote.direct")
    }

    /// Only some relays may be used (`only` lists them).
    pub fn only_preset(&self) -> bool {
        self.policy.only_list("remote.relay.connect").is_some()
    }

    /// The relays every user gets.
    pub fn preset(&self) -> &[Relay] {
        &self.policy.preset_relays
    }

    /// What the policy says of the relay by its host and by its fingerprint.
    fn verdicts(&self, relay: &Relay) -> [Decision; 2] {
        [
            self.policy
                .decide("remote.relay.connect", Some(&relay.host)),
            self.policy
                .decide("remote.relay.connect", Some(relay.fingerprint.as_str())),
        ]
    }

    /// Whether `relay` may be used: not named by `never`, and named by `only` (by host or by
    /// fingerprint) where that lists relays.
    pub fn check_relay(&self, relay: &Relay) -> Result<(), Refusal> {
        if !self.enabled() {
            return Err(Refusal::Disabled);
        }
        let verdicts = self.verdicts(relay);
        let forbidden = |d: &Decision| matches!(d, Decision::Deny(Reason::ResourceForbidden));
        if verdicts.iter().any(forbidden)
            || !verdicts.iter().any(|d| !matches!(d, Decision::Deny(_)))
        {
            return Err(Refusal::Relay);
        }
        Ok(())
    }

    /// Whether `relay`, whose fingerprint is not known yet, may be contacted to fetch it:
    /// [`check_relay`](Self::check_relay) by host; a list with fingerprints decides at "Add".
    pub fn check_probe(&self, relay: &Relay) -> Result<(), Refusal> {
        if !self.enabled() {
            return Err(Refusal::Disabled);
        }
        let by_host = self
            .policy
            .decide("remote.relay.connect", Some(&relay.host));
        if matches!(by_host, Decision::Deny(Reason::ResourceForbidden)) {
            return Err(Refusal::Relay);
        }
        let list_has_fingerprint = self
            .policy
            .only_list("remote.relay.connect")
            .is_some_and(|list| list.iter().any(|e| RelayFingerprint::parse(e).is_some()));
        match by_host {
            Decision::Deny(_) if !list_has_fingerprint => Err(Refusal::Relay),
            _ => Ok(()),
        }
    }

    /// Whether the direct path may be switched on.
    pub fn check_direct(&self) -> Result<(), Refusal> {
        if !self.enabled() {
            Err(Refusal::Disabled)
        } else if !self.policy.allows("remote.direct", None) {
            Err(Refusal::Direct)
        } else {
            Ok(())
        }
    }

    /// The relays in effect: the preset ones first (they win over a user relay of the same
    /// name), then the user's.
    pub fn effective(&self, user: &[Relay]) -> Vec<Relay> {
        let mut out = self.policy.preset_relays.clone();
        out.extend(user.iter().filter(|r| !self.is_preset(&r.name)).cloned());
        out
    }

    /// Whether `name` is a preset relay (the user cannot edit or remove it).
    pub fn is_preset(&self, name: &str) -> bool {
        self.policy.preset_relays.iter().any(|p| p.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::parse;
    use crate::remote::paths::relays::tests::{relay, FP};

    const OTHER: &str = "cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34";

    fn rules(text: &str) -> RemoteRules {
        let parsed = parse(&format!("version = 3\n{text}"));
        assert_eq!(parsed.broken, None, "{text}");
        assert_eq!(parsed.problems, [], "{text}");
        RemoteRules::of(&parsed.policy)
    }

    #[test]
    fn relays_are_preset_allowed_and_forbidden_by_the_policy() {
        let rules = rules(&format!(
            "[rights]\nonly = [\"remote.relay.connect={FP}\"]\nnever = [\"remote.relay.connect=bad.example\"]\ndeny = [\"remote.direct\"]\n\
             [remote]\npreset_relays = [\"office=patina-relay://relay.corp.example:7443?mode=tls&fp={OTHER}\"]\n"
        ));
        assert_eq!(rules.preset().len(), 1);
        let office = &rules.preset()[0];
        assert_eq!((office.name.as_str(), office.port), ("office", 7443));
        // Allowed by fingerprint; a preset relay is allowed although not listed.
        assert_eq!(rules.check_relay(&relay("home")), Ok(()));
        assert_eq!(rules.check_relay(office), Ok(()));
        let mut other = relay("x");
        other.fingerprint = RelayFingerprint::parse(OTHER).unwrap();
        other.host = "elsewhere.example".into();
        assert_eq!(rules.check_relay(&other), Ok(()), "by its fingerprint");
        other.fingerprint = RelayFingerprint::parse(&FP.replace('a', "b")).unwrap();
        assert_eq!(rules.check_relay(&other), Err(Refusal::Relay));
        let mut bad = relay("bad");
        bad.host = "bad.example".into();
        assert_eq!(rules.check_relay(&bad), Err(Refusal::Relay));
        assert_eq!(rules.check_direct(), Err(Refusal::Direct));
        // A fingerprint is not known yet while probing: the list with fingerprints decides later.
        assert_eq!(rules.check_probe(&other), Ok(()));
        assert_eq!(rules.check_probe(&bad), Err(Refusal::Relay));
    }

    #[test]
    fn a_forbidden_relay_is_forbidden_with_the_root_dot_too() {
        let rules = rules("[rights]\nnever = [\"remote.relay.connect=bad.example\"]\n");
        for host in ["bad.example", "Bad.Example.", "bad.example."] {
            let mut bad = relay("bad");
            bad.host = host.into();
            assert_eq!(rules.check_relay(&bad), Err(Refusal::Relay), "{host}");
            assert_eq!(rules.check_probe(&bad), Err(Refusal::Relay), "{host}");
        }
        assert_eq!(rules.check_relay(&relay("home")), Ok(()));
    }

    #[test]
    fn a_forbidden_address_is_forbidden_in_every_spelling() {
        let rules = rules("[rights]\nnever = [\"remote.relay.connect=10.1.2.3\"]\n");
        for host in [
            "10.1.2.3",
            "::ffff:10.1.2.3",
            "::ffff:a01:203",
            "::10.1.2.3",
            "::FFFF:A01:203",
        ] {
            let mut bad = relay("bad");
            bad.host = host.into();
            assert!(crate::remote::paths::relays::host_ok(host), "{host}");
            assert_eq!(rules.check_relay(&bad), Err(Refusal::Relay), "{host}");
            assert_eq!(rules.check_probe(&bad), Err(Refusal::Relay), "{host}");
        }
        // Forms the resolver would read as 10.1.2.3 are no relay host at all.
        for host in [
            "010.1.2.3",
            "0xa.1.2.3",
            "10.66051",
            "167838211",
            "10.1.2.0x3",
        ] {
            assert!(!crate::remote::paths::relays::host_ok(host), "{host}");
        }
        assert_eq!(rules.check_relay(&relay("home")), Ok(()));
    }

    #[test]
    fn no_policy_restricts_nothing_and_deny_stops_all() {
        let open = RemoteRules::unrestricted();
        assert_eq!(open.check_relay(&relay("home")), Ok(()));
        assert_eq!(open.check_direct(), Ok(()));
        assert!(open.enabled() && open.preset().is_empty());
        for off in [
            rules("[rights]\ndeny = [\"remote.*\"]\n"),
            RemoteRules::strictest(),
        ] {
            assert!(!off.enabled());
            assert_eq!(off.check_relay(&relay("home")), Err(Refusal::Disabled));
            assert_eq!(off.check_probe(&relay("home")), Err(Refusal::Disabled));
            assert_eq!(off.check_direct(), Err(Refusal::Disabled));
        }
        for refusal in [Refusal::Disabled, Refusal::Relay, Refusal::Direct] {
            assert!(!refusal.message().is_empty());
        }
    }

    #[test]
    fn preset_relays_win_over_a_user_relay_of_the_same_name() {
        let rules = rules(&format!(
            "[remote]\npreset_relays = [\"office=patina-relay://relay.corp.example:7443?mode=tls&fp={OTHER}\"]\n"
        ));
        let user = vec![relay("office"), relay("home")];
        let all = rules.effective(&user);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].port, 7443);
        assert!(rules.is_preset("office") && !rules.is_preset("home"));
    }
}
