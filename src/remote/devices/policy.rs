// SPDX-License-Identifier: GPL-3.0-or-later
//! The keys of the `[remote]` table of the system policy that belong to the paired devices: the
//! highest trust level any device may have, how long a guest may stay at most, and whether
//! every connection needs the touch of a security key.
//!
//! ```toml
//! [remote]
//! max_trust_level = "trusted"   # own, trusted, guest or none (no device is let in)
//! max_guest_minutes = 60        # a guest grant ends after this at the latest
//! require_security_key = true   # devices without a security key are not let in or reached
//! ```
//!
//! A device whose stored level is above the policy's is treated as a device of the policy's
//! level (it needs the confirmation of that level and gets at most its rights); its stored
//! level stays and counts again once the policy allows it. A value Patina does not understand
//! makes the setting as strict as possible (`none`, or guests not at all).

use patina_link::{Grant, Rights, TrustLevel};

use crate::config::Value;
use crate::i18n::{fill, tr};

/// The longest guest grant without a policy: one week.
pub const MAX_GUEST_MINUTES: u64 = 7 * 24 * 60;

/// What the policy allows for paired devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRules {
    /// The highest level a device may have; `None`: no device is let in at all.
    pub max_level: Option<TrustLevel>,
    /// The longest guest grant, in minutes (0: no guests).
    pub max_guest_minutes: u64,
    /// Only devices with a security key (`fido.rs`) connect, either way.
    pub require_security_key: bool,
}

impl DeviceRules {
    pub fn unrestricted() -> Self {
        Self {
            max_level: Some(TrustLevel::Own),
            max_guest_minutes: MAX_GUEST_MINUTES,
            require_security_key: false,
        }
    }

    pub fn strictest() -> Self {
        Self {
            max_level: None,
            max_guest_minutes: 0,
            require_security_key: true,
        }
    }

    /// The level the policy lets a device of `level` have (`None`: it is not let in).
    pub fn level(&self, level: TrustLevel) -> Option<TrustLevel> {
        let level = level.min(self.max_level?);
        (level != TrustLevel::Guest || self.max_guest_minutes > 0).then_some(level)
    }

    /// Whether a device may be paired or set to `level`.
    pub fn allows(&self, level: TrustLevel) -> bool {
        self.level(level) == Some(level)
    }

    /// `grant` as the policy lets it count: the level lowered to the policy's, and a guest
    /// grant ending no later than the policy's longest guest time from `granted_at` on.
    /// `None`: the device is not let in.
    pub fn clamp(&self, grant: &Grant, granted_at: u64) -> Option<Grant> {
        let level = self.level(grant.level)?;
        let mut expires_at = grant.expires_at;
        if level == TrustLevel::Guest {
            let latest = granted_at.saturating_add(self.max_guest_minutes * 60);
            // A guest without an end gets nothing anyway (`Grant::effective`).
            expires_at = expires_at.map(|end| end.min(latest));
        }
        Some(Grant {
            level,
            rights: grant.rights.intersection(level.max_rights()),
            expires_at,
        })
    }

    pub(crate) fn apply(&mut self, key: &str, value: Value) -> bool {
        match (key, value) {
            ("max_trust_level", Value::Str(name)) => match name.as_str() {
                "none" => self.max_level = None,
                name => match level_of_id(name) {
                    Some(level) => self.max_level = Some(level),
                    None => return false,
                },
            },
            ("max_guest_minutes", Value::Int(minutes)) if minutes >= 0 => {
                self.max_guest_minutes = (minutes as u64).min(MAX_GUEST_MINUTES);
            }
            ("require_security_key", Value::Bool(on)) => self.require_security_key = on,
            _ => return false,
        }
        true
    }

    pub(crate) fn make_strictest(&mut self, key: &str) -> bool {
        match key {
            "max_trust_level" => self.max_level = None,
            "max_guest_minutes" => self.max_guest_minutes = 0,
            "require_security_key" => self.require_security_key = true,
            _ => return false,
        }
        true
    }

    /// The rows of the Policy page (only what differs from no policy).
    pub fn summary(&self) -> Vec<(String, String)> {
        let mut rows = Vec::new();
        if self.max_level != Some(TrustLevel::Own) {
            rows.push((
                tr("Highest trust level of paired devices").to_owned(),
                self.max_level
                    .map_or(tr("No device is let in"), level_label)
                    .to_owned(),
            ));
        }
        if self.max_guest_minutes != MAX_GUEST_MINUTES {
            rows.push((
                tr("Longest guest access").to_owned(),
                if self.max_guest_minutes == 0 {
                    tr("No guests").to_owned()
                } else {
                    fill(
                        tr("{minutes} min"),
                        &[("minutes", &self.max_guest_minutes.to_string())],
                    )
                },
            ));
        }
        if self.require_security_key {
            rows.push((
                tr("Security key for paired devices").to_owned(),
                tr("Required for every connection").to_owned(),
            ));
        }
        rows
    }
}

/// The id of a level in files and the policy.
pub fn level_id(level: TrustLevel) -> &'static str {
    match level {
        TrustLevel::Own => "own",
        TrustLevel::Trusted => "trusted",
        TrustLevel::Guest => "guest",
    }
}

pub fn level_of_id(id: &str) -> Option<TrustLevel> {
    Some(match id {
        "own" => TrustLevel::Own,
        "trusted" => TrustLevel::Trusted,
        "guest" => TrustLevel::Guest,
        _ => return None,
    })
}

/// The level as the user reads it.
pub fn level_label(level: TrustLevel) -> &'static str {
    match level {
        TrustLevel::Own => tr("Own device"),
        TrustLevel::Trusted => tr("Trusted"),
        TrustLevel::Guest => tr("Guest"),
    }
}

/// The five rights in display order with their names.
pub fn right_names() -> [(Rights, &'static str); 5] {
    [
        (Rights::VIEW, tr("view")),
        (Rights::TYPE, tr("type")),
        (Rights::EXISTING_SESSIONS, tr("existing sessions")),
        (Rights::NEW_SESSIONS, tr("new sessions")),
        (Rights::FILES, tr("files")),
    ]
}

/// "view, type" (or "no rights").
pub fn rights_label(rights: Rights) -> String {
    let names: Vec<&str> = right_names()
        .into_iter()
        .filter(|(right, _)| rights.contains(*right))
        .map(|(_, name)| name)
        .collect();
    if names.is_empty() {
        tr("no rights").to_owned()
    } else {
        names.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_policy_lowers_levels_and_bounds_guests() {
        let own = Grant {
            level: TrustLevel::Own,
            rights: Rights::ALL,
            expires_at: None,
        };
        assert_eq!(DeviceRules::unrestricted().clamp(&own, 0), Some(own));
        let mut rules = DeviceRules::unrestricted();
        assert!(rules.apply("max_trust_level", Value::Str(String::from("trusted"))));
        let clamped = rules.clamp(&own, 0).unwrap();
        assert_eq!(clamped.level, TrustLevel::Trusted);
        assert_eq!(clamped.rights, Rights::VIEW.union(Rights::TYPE));
        assert!(!rules.allows(TrustLevel::Own) && rules.allows(TrustLevel::Guest));
        // Guests end by the policy's time at the latest.
        assert!(rules.apply("max_guest_minutes", Value::Int(30)));
        let guest = Grant {
            level: TrustLevel::Guest,
            rights: Rights::VIEW,
            expires_at: Some(10_000),
        };
        assert_eq!(rules.clamp(&guest, 100).unwrap().expires_at, Some(1900));
        assert_eq!(rules.clamp(&guest, 9_900).unwrap().expires_at, Some(10_000));
        // No guests, no devices.
        assert!(rules.apply("max_guest_minutes", Value::Int(0)));
        assert_eq!(rules.clamp(&guest, 0), None);
        assert!(rules.apply("max_trust_level", Value::Str(String::from("none"))));
        assert_eq!(rules.clamp(&own, 0), None);
        // What is not understood is as strict as possible.
        let mut rules = DeviceRules::unrestricted();
        assert!(!rules.apply("max_trust_level", Value::Str(String::from("root"))));
        assert!(rules.make_strictest("max_trust_level"));
        assert_eq!(rules.max_level, None);
        assert!(!rules.apply("max_guest_minutes", Value::Int(-1)));
        assert!(!rules.summary().is_empty());
        assert!(DeviceRules::unrestricted().summary().is_empty());
        // The security key: required by the key, and when it is not understood.
        let mut rules = DeviceRules::unrestricted();
        assert!(rules.apply("require_security_key", Value::Bool(true)));
        assert!(rules.require_security_key && !rules.summary().is_empty());
        let mut rules = DeviceRules::unrestricted();
        assert!(!rules.apply("require_security_key", Value::Int(1)));
        assert!(rules.make_strictest("require_security_key"));
        assert!(rules.require_security_key);
    }
}
