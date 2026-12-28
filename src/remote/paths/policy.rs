// SPDX-License-Identifier: GPL-3.0-or-later
//! The keys of the `[remote]` table of the system policy that belong to the paths: remote
//! access at all, the relays it may use and the direct path. (The trust levels in the same
//! table are the devices' keys, `remote/devices/policy.rs`.)
//!
//! ```toml
//! [remote]
//! enabled = true                     # false: no remote access at all (no relay, no direct path)
//! preset_relays = ["office=patina-relay://relay.corp.example:7443?mode=tls&fp=ab12…"]
//! relays = ["ab12…", "relay.corp.example"]   # only relays with these fingerprints or hosts
//! forbidden_relays = ["relay.other.example"] # never these
//! direct_path = false                # forbid the direct path (LAN, WireGuard)
//! ```
//!
//! The outer layer of every relay connection is always post-quantum; an old `outer_pq_only`
//! key is accepted and ignored (`remote/share/policy.rs`).
//!
//! Preset relays appear in every user's relay list and cannot be edited or removed there; the
//! user still needs an access key for them (an invitation). A value Patina does not understand
//! makes that setting as strict as possible, as for every table of the policy.

use crate::config::Value;
use crate::i18n::{fill, tr};

use super::relays::{self, Relay, RelayFingerprint};

/// The most preset relays.
const MAX_PRESET: usize = 16;

/// What the policy allows for remote access.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteRules {
    pub enabled: bool,
    /// Relays every user gets (from `preset_relays`).
    pub preset: Vec<Relay>,
    /// `None`: any relay; `Some(list)`: only relays whose fingerprint or host is listed.
    pub relays: Option<Vec<String>>,
    /// Relays never used (fingerprints or hosts).
    pub forbidden: Vec<String>,
    pub direct_path: bool,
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

/// Whether `entry` (a fingerprint or a host) names `relay`.
fn names(entry: &str, relay: &Relay) -> bool {
    match RelayFingerprint::parse(entry) {
        Some(fp) => fp == relay.fingerprint,
        None => entry.eq_ignore_ascii_case(&relay.host),
    }
}

/// Reads `name=patina-relay://…` (the invitation line without a code).
fn preset_relay(item: &str) -> Option<Relay> {
    let (name, url) = item.split_once('=')?;
    // An invitation line without its code (a placeholder of the right form stands in).
    if url.contains("code=") {
        return None;
    }
    let url = format!("{url}&code={}", "a".repeat(32));
    let invite = relays::parse_invite(&url)?;
    let relay = Relay {
        name: name.trim().to_owned(),
        host: invite.host,
        port: invite.port,
        mode: invite.mode,
        path: invite.path,
        fingerprint: invite.fingerprint,
    };
    relay.valid().then_some(relay)
}

impl RemoteRules {
    pub fn unrestricted() -> Self {
        Self {
            enabled: true,
            preset: Vec::new(),
            relays: None,
            forbidden: Vec::new(),
            direct_path: true,
        }
    }

    pub fn strictest() -> Self {
        Self {
            enabled: false,
            preset: Vec::new(),
            relays: Some(Vec::new()),
            forbidden: Vec::new(),
            direct_path: false,
        }
    }

    /// Whether `relay` may be used.
    pub fn check_relay(&self, relay: &Relay) -> Result<(), Refusal> {
        if !self.enabled {
            return Err(Refusal::Disabled);
        }
        if self.forbidden.iter().any(|e| names(e, relay)) {
            return Err(Refusal::Relay);
        }
        let preset = self.preset.iter().any(|p| p == relay);
        match &self.relays {
            Some(list) if !preset && !list.iter().any(|e| names(e, relay)) => Err(Refusal::Relay),
            _ => Ok(()),
        }
    }

    /// Whether `relay`, whose fingerprint is not known yet, may be contacted to fetch it:
    /// [`check_relay`](Self::check_relay) by host; a list with fingerprints decides at "Add".
    pub fn check_probe(&self, relay: &Relay) -> Result<(), Refusal> {
        if !self.enabled {
            return Err(Refusal::Disabled);
        }
        let by_host = |entry: &String| {
            RelayFingerprint::parse(entry).is_none() && names(entry, relay)
        };
        if self.forbidden.iter().any(by_host) {
            return Err(Refusal::Relay);
        }
        let fingerprint = |entry: &String| RelayFingerprint::parse(entry).is_some();
        match &self.relays {
            Some(list) if !list.iter().any(|e| by_host(e) || fingerprint(e)) => Err(Refusal::Relay),
            _ => Ok(()),
        }
    }

    /// Whether the direct path may be switched on.
    pub fn check_direct(&self) -> Result<(), Refusal> {
        if !self.enabled {
            Err(Refusal::Disabled)
        } else if !self.direct_path {
            Err(Refusal::Direct)
        } else {
            Ok(())
        }
    }

    /// The relays in effect: the preset ones first (they win over a user relay of the same
    /// name), then the user's.
    pub fn effective(&self, user: &[Relay]) -> Vec<Relay> {
        let mut out = self.preset.clone();
        out.extend(
            user.iter()
                .filter(|r| !self.preset.iter().any(|p| p.name == r.name))
                .cloned(),
        );
        out
    }

    /// Whether `name` is a preset relay (the user cannot edit or remove it).
    pub fn is_preset(&self, name: &str) -> bool {
        self.preset.iter().any(|p| p.name == name)
    }

    pub(crate) fn apply(&mut self, key: &str, value: Value) -> bool {
        let entry_ok = |e: &String| RelayFingerprint::parse(e).is_some() || relays::host_ok(e);
        match (key, value) {
            ("enabled", Value::Bool(on)) => self.enabled = on,
            ("direct_path", Value::Bool(on)) => self.direct_path = on,
            ("relays", Value::Array(list)) if list.iter().all(entry_ok) => self.relays = Some(list),
            ("forbidden_relays", Value::Array(list)) if list.iter().all(entry_ok) => {
                self.forbidden = list
            }
            ("preset_relays", Value::Array(items)) if items.len() <= MAX_PRESET => {
                let parsed: Option<Vec<Relay>> = items.iter().map(|i| preset_relay(i)).collect();
                match parsed {
                    Some(list) => self.preset = list,
                    None => return false,
                }
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn make_strictest(&mut self, key: &str) -> bool {
        match key {
            "enabled" => self.enabled = false,
            "direct_path" => self.direct_path = false,
            "relays" => self.relays = Some(Vec::new()),
            // A forbidden list that cannot be read: no relay at all.
            "forbidden_relays" => self.relays = Some(Vec::new()),
            "preset_relays" => self.preset = Vec::new(),
            _ => return false,
        }
        true
    }

    /// The rows of the Policy page.
    pub fn summary(&self) -> Vec<(String, String)> {
        let allowed = |on: bool| if on { tr("Allowed") } else { tr("Not allowed") }.to_owned();
        let mut rows = vec![(tr("Remote access").to_owned(), allowed(self.enabled))];
        if !self.enabled {
            return rows;
        }
        let relays = match &self.relays {
            None => tr("Any relay").to_owned(),
            Some(list) if list.is_empty() => tr("None").to_owned(),
            Some(list) => fill(tr("Only these: {list}"), &[("list", &list.join(", "))]),
        };
        rows.push((tr("Relays").to_owned(), relays));
        if !self.forbidden.is_empty() {
            rows.push((tr("Forbidden relays").to_owned(), self.forbidden.join(", ")));
        }
        if !self.preset.is_empty() {
            let names: Vec<&str> = self.preset.iter().map(|r| r.name.as_str()).collect();
            rows.push((tr("Preset relays").to_owned(), names.join(", ")));
        }
        rows.push((tr("Direct path").to_owned(), allowed(self.direct_path)));
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::parse;
    use crate::remote::paths::relays::tests::{relay, FP};

    const OTHER: &str = "cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34cd34";

    #[test]
    fn relays_are_preset_allowed_and_forbidden_by_the_policy() {
        let text = format!(
            "[remote]\n\
             preset_relays = [\"office=patina-relay://relay.corp.example:7443?mode=tls&fp={OTHER}\"]\n\
             relays = [\"{FP}\"]\n\
             forbidden_relays = [\"bad.example\"]\n\
             direct_path = false\n"
        );
        let parsed = parse(&text);
        assert_eq!(parsed.problems, []);
        let rules = parsed.policy.remote;
        assert_eq!(rules.preset.len(), 1);
        let office = &rules.preset[0];
        assert_eq!((office.name.as_str(), office.port), ("office", 7443));
        // Allowed by fingerprint; a preset relay is allowed although not listed.
        assert_eq!(rules.check_relay(&relay("home")), Ok(()));
        assert_eq!(rules.check_relay(office), Ok(()));
        let mut other = relay("x");
        other.fingerprint = RelayFingerprint::parse(OTHER).unwrap();
        other.host = "elsewhere.example".into();
        assert_eq!(rules.check_relay(&other), Err(Refusal::Relay));
        let mut bad = relay("bad");
        bad.host = "BAD.example".into();
        assert_eq!(rules.check_relay(&bad), Err(Refusal::Relay));
        assert_eq!(rules.check_direct(), Err(Refusal::Direct));
        // The preset relay comes first and wins over a user relay of the same name.
        let user = vec![relay("office"), relay("home")];
        let names: Vec<_> = rules
            .effective(&user)
            .into_iter()
            .map(|r| (r.name, r.host))
            .collect();
        assert_eq!(
            names,
            [
                ("office".to_string(), "relay.corp.example".to_string()),
                ("home".to_string(), "relay.example.org".to_string())
            ]
        );
        assert!(rules.is_preset("office"));
        assert!(rules.summary().len() >= 5);
    }

    #[test]
    fn fetching_a_fingerprint_contacts_no_relay_the_policy_rules_out() {
        let rules = |text: &str| parse(text).policy.remote;
        let mut bad = relay("bad");
        bad.host = "bad.example".into();
        let forbidden = rules("[remote]\nforbidden_relays = [\"BAD.example\"]\n");
        assert_eq!(forbidden.check_probe(&bad), Err(Refusal::Relay));
        assert_eq!(forbidden.check_probe(&relay("a")), Ok(()));
        // Only hosts listed: another host is not contacted.
        let hosts = rules("[remote]\nrelays = [\"relay.corp.example\"]\n");
        assert_eq!(hosts.check_probe(&bad), Err(Refusal::Relay));
        // Fingerprints listed: the fingerprint decides after the fetch, at "Add".
        let prints = rules(&format!("[remote]\nrelays = [\"{FP}\"]\n"));
        assert_eq!(prints.check_probe(&bad), Ok(()));
        let off = rules("[remote]\nenabled = false\n");
        assert_eq!(off.check_probe(&relay("a")), Err(Refusal::Disabled));
    }

    #[test]
    fn remote_access_can_be_switched_off() {
        let rules = parse("[remote]\nenabled = false\n").policy.remote;
        assert_eq!(rules.check_relay(&relay("a")), Err(Refusal::Disabled));
        assert_eq!(rules.check_direct(), Err(Refusal::Disabled));
        assert_eq!(rules.summary().len(), 1);
    }

    #[test]
    fn values_that_are_not_understood_are_as_strict_as_possible() {
        let parsed = parse("[remote]\nrelays = [\"not a host\"]\nmax_trust_level = \"own\"\n");
        // Only the relay list is a problem: the devices' key of the same table is theirs.
        assert_eq!(parsed.problems.len(), 1);
        assert!(format!("{:?}", parsed.problems[0]).contains("\"relays\""));
        let odd = parsed.policy.remote;
        assert_eq!(odd.relays, Some(Vec::new()));
        assert!(odd.enabled);
        let forbidden = parse("[remote]\nforbidden_relays = [\"a b\"]\n")
            .policy
            .remote;
        assert_eq!(forbidden.relays, Some(Vec::new()));
        let preset = parse("[remote]\npreset_relays = [\"x=https://h\"]\n")
            .policy
            .remote;
        assert!(preset.preset.is_empty());
        let open = RemoteRules::unrestricted();
        assert_eq!(open.check_relay(&relay("a")), Ok(()));
        assert_eq!(open.check_direct(), Ok(()));
    }
}
