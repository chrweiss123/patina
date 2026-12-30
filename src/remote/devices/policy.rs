// SPDX-License-Identifier: GPL-3.0-or-later
//! What the system policy allows for paired devices, asked of the rights engine: which trust
//! levels (`remote.pair` on `own`, `trusted`, `guest`), the longest guest access and whether a
//! security key is needed every time (the keys of `[remote]`).
//!
//! ```toml
//! [rights]
//! only = ["remote.pair=own", "remote.pair=trusted"]   # no guests
//! [remote]
//! max_guest_minutes = 60            # the longest guest access
//! require_security_key = true       # a security key for every connection of a paired device
//! ```

use patina_link::{Grant, Rights, TrustLevel};

use crate::i18n::tr;
use crate::policy::{Policy, MAX_GUEST_MINUTES};

/// What the policy allows for devices, as it was when this was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRules {
    /// Which trust levels may be given: own, trusted, guest.
    pub allowed: [bool; 3],
    pub max_guest_minutes: u64,
    pub require_security_key: bool,
    /// The rights no device may have, whatever its level: those the policy closes
    /// (`remote.view`, `remote.type`, `remote.sessions.*`, `remote.files`).
    pub closed: Rights,
}

/// The levels from the highest down.
const LEVELS: [TrustLevel; 3] = [TrustLevel::Own, TrustLevel::Trusted, TrustLevel::Guest];

impl DeviceRules {
    /// The rules of `policy`: a guest needs `max_guest_minutes` above 0 as well.
    pub fn of(policy: &Policy) -> Self {
        let mut allowed = [false; 3];
        for (slot, level) in allowed.iter_mut().zip(LEVELS) {
            *slot = policy.allows("remote.pair", Some(level_id(level)));
        }
        allowed[2] &= policy.max_guest_minutes > 0;
        let closed = right_ids()
            .into_iter()
            .filter(|(_, id)| !policy.allows(id, None))
            .fold(Rights::NONE, |all, (right, _)| all.union(right));
        Self {
            closed,
            allowed,
            max_guest_minutes: policy.max_guest_minutes,
            require_security_key: policy.require_security_key,
        }
    }

    /// The rules of the policy in effect.
    pub fn current() -> Self {
        Self::of(crate::policy::current())
    }

    pub fn unrestricted() -> Self {
        Self::of(&Policy::unrestricted())
    }

    pub fn strictest() -> Self {
        Self::of(&Policy::strictest())
    }

    /// The level a device that was given `level` gets: the highest allowed level that is not
    /// above it; `None`: no level is allowed that low (a guest only with guest access).
    pub fn level(&self, level: TrustLevel) -> Option<TrustLevel> {
        LEVELS
            .into_iter()
            .zip(self.allowed)
            .find(|(candidate, open)| *open && *candidate <= level)
            .map(|(candidate, _)| candidate)
    }

    /// Whether devices may be given exactly `level`.
    pub fn allows(&self, level: TrustLevel) -> bool {
        self.level(level) == Some(level)
    }

    /// `grant` as the policy lets it stand: the level clamped, the rights cut to the level's,
    /// a guest's end no later than `max_guest_minutes` after `granted_at` (seconds). `None`:
    /// no level is allowed for it.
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
            rights: grant
                .rights
                .intersection(level.max_rights())
                .without(self.closed),
            expires_at,
        })
    }
}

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

/// The five rights and their ids in the rights catalogue.
fn right_ids() -> [(Rights, &'static str); 5] {
    [
        (Rights::VIEW, "remote.view"),
        (Rights::TYPE, "remote.type"),
        (Rights::EXISTING_SESSIONS, "remote.sessions.existing"),
        (Rights::NEW_SESSIONS, "remote.sessions.new"),
        (Rights::FILES, "remote.files"),
    ]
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

    fn rules(text: &str) -> DeviceRules {
        let parsed = crate::policy::parse(&format!("version = 3\n{text}"));
        assert_eq!(parsed.broken, None, "{text}");
        DeviceRules::of(&parsed.policy)
    }

    #[test]
    fn a_closed_right_is_cut_from_every_level() {
        assert_eq!(DeviceRules::unrestricted().closed, Rights::NONE);
        let r = rules("[rights]\ndeny = [\"remote.type\", \"remote.files\"]\n");
        assert_eq!(r.closed, Rights::TYPE.union(Rights::FILES));
        let own = Grant {
            level: TrustLevel::Own,
            rights: Rights::ALL,
            expires_at: None,
        };
        let kept = r.clamp(&own, 0).unwrap().rights;
        assert!(kept.contains(Rights::VIEW) && kept.contains(Rights::NEW_SESSIONS));
        assert!(!kept.contains(Rights::TYPE) && !kept.contains(Rights::FILES));
        // Everything closed (`[remote] enabled = false`): nothing is left of any level.
        let none = DeviceRules::of(&Policy::strictest());
        assert_eq!(none.closed, Rights::ALL);
        // The strictest policy (an unreadable file) also leaves no level to pair with.
        assert!(!none.allowed.contains(&true));
        // A level never gets what it did not have before.
        let trusted = Grant {
            level: TrustLevel::Trusted,
            rights: Rights::ALL,
            expires_at: None,
        };
        assert_eq!(
            DeviceRules::unrestricted()
                .clamp(&trusted, 0)
                .unwrap()
                .rights,
            TrustLevel::Trusted.max_rights()
        );
    }

    #[test]
    fn levels_are_resources_of_remote_pair() {
        assert!(DeviceRules::unrestricted().allows(TrustLevel::Own));
        let r = rules("[rights]\nonly = [\"remote.pair=trusted\", \"remote.pair=guest\"]\n[remote]\nmax_guest_minutes = 30\n");
        assert!(
            !r.allows(TrustLevel::Own)
                && r.allows(TrustLevel::Trusted)
                && r.allows(TrustLevel::Guest)
        );
        // An own device given more than the policy allows is let in as trusted.
        assert_eq!(r.level(TrustLevel::Own), Some(TrustLevel::Trusted));
        let own = Grant {
            level: TrustLevel::Own,
            rights: TrustLevel::Own.max_rights(),
            expires_at: None,
        };
        assert_eq!(r.clamp(&own, 0).unwrap().level, TrustLevel::Trusted);
        let guest = Grant {
            level: TrustLevel::Guest,
            rights: Rights::VIEW,
            expires_at: Some(10_000),
        };
        assert_eq!(r.clamp(&guest, 100).unwrap().expires_at, Some(1900));
        assert_eq!(r.clamp(&guest, 9_900).unwrap().expires_at, Some(10_000));
    }

    #[test]
    fn no_guest_minutes_no_guests_and_strictest_lets_nobody_in() {
        let r = rules("[remote]\nmax_guest_minutes = 0\n");
        assert!(!r.allows(TrustLevel::Guest) && r.allows(TrustLevel::Own));
        let own = Grant {
            level: TrustLevel::Own,
            rights: TrustLevel::Own.max_rights(),
            expires_at: None,
        };
        let strict = DeviceRules::strictest();
        assert_eq!(strict.allowed, [false; 3]);
        assert_eq!(strict.clamp(&own, 0), None);
        assert!(strict.require_security_key);
        assert!(rules("[remote]\nrequire_security_key = true\n").require_security_key);
        assert!(!DeviceRules::unrestricted().require_security_key);
    }
}
