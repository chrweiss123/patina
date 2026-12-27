//! Trust levels, rights and the control messages that carry them inside an established
//! session. Only the *target* device decides what a peer may do (end to end); the relay never
//! sees any of this.
//!
//! | Level   | Confirmation on the target | Rights                                          |
//! |---------|----------------------------|-------------------------------------------------|
//! | Own     | none                       | as set at pairing (any of the five rights)      |
//! | Trusted | every connection           | view / type only in shared sessions             |
//! | Guest   | always                     | view; type only once released, time-limited     |
//!
//! A guest's right to type is a ceiling, never active by itself: the sharer releases it for one
//! share session and withdraws it again with one click (the sharing enforces this; it is never
//! on by default).
//!
//! Rights can be narrowed within a level at any time; [`Grant::effective`] clamps whatever is
//! stored to what the level allows, so a stored grant can never exceed its level.

use crate::error::{Error, Result};
use crate::wire::{Reader, Writer};

/// How much a paired device is trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum TrustLevel {
    /// A guest: one-time code, always confirmed, time-limited; watches, and types only where
    /// the sharer released it.
    Guest = 1,
    /// A trusted device: every connection is confirmed on the target.
    Trusted = 2,
    /// One of my own devices: no confirmation.
    Own = 3,
}

impl TrustLevel {
    /// From the wire value.
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::Guest,
            2 => Self::Trusted,
            3 => Self::Own,
            _ => return None,
        })
    }

    /// The most a device of this level may ever get.
    pub fn max_rights(self) -> Rights {
        match self {
            TrustLevel::Own => Rights::ALL,
            TrustLevel::Trusted => Rights::VIEW.union(Rights::TYPE),
            // TYPE only ever takes effect after the sharer's explicit release (sharing).
            TrustLevel::Guest => Rights::VIEW.union(Rights::TYPE),
        }
    }

    /// Whether the target must confirm each connection.
    pub fn needs_confirmation(self) -> bool {
        self != TrustLevel::Own
    }
}

/// A set of rights (bit flags).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Rights(u8);

impl Rights {
    /// No rights.
    pub const NONE: Rights = Rights(0);
    /// Watch a session.
    pub const VIEW: Rights = Rights(1);
    /// Type into a session.
    pub const TYPE: Rights = Rights(2);
    /// Attach to existing sessions (beyond explicitly shared ones).
    pub const EXISTING_SESSIONS: Rights = Rights(4);
    /// Open new sessions.
    pub const NEW_SESSIONS: Rights = Rights(8);
    /// Transfer files.
    pub const FILES: Rights = Rights(16);
    /// Everything.
    pub const ALL: Rights = Rights(31);

    /// From the wire value; unknown bits are refused.
    pub fn from_bits(bits: u8) -> Option<Self> {
        (bits & !Self::ALL.0 == 0).then_some(Self(bits))
    }

    /// The wire value.
    pub fn bits(self) -> u8 {
        self.0
    }

    /// Whether all of `other` is in `self`.
    pub fn contains(self, other: Rights) -> bool {
        self.0 & other.0 == other.0
    }

    /// Both sets together.
    pub const fn union(self, other: Rights) -> Rights {
        Rights(self.0 | other.0)
    }

    /// Only what is in both.
    pub const fn intersection(self, other: Rights) -> Rights {
        Rights(self.0 & other.0)
    }

    /// `self` without `other`.
    pub const fn without(self, other: Rights) -> Rights {
        Rights(self.0 & !other.0)
    }

    /// Whether empty.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// What a paired device is allowed: its level, the rights within it, and an optional end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    /// The trust level.
    pub level: TrustLevel,
    /// The rights as stored (may be narrower than the level allows).
    pub rights: Rights,
    /// End of the grant, seconds since the Unix epoch (`None`: no end; guests always have one).
    pub expires_at: Option<u64>,
}

impl Grant {
    /// The rights that apply at `now_unix`: none after the end, and never more than the level
    /// allows (a guest without an end gets nothing).
    pub fn effective(&self, now_unix: u64) -> Rights {
        match self.expires_at {
            Some(end) if now_unix >= end => return Rights::NONE,
            None if self.level == TrustLevel::Guest => return Rights::NONE,
            _ => {}
        }
        self.rights.intersection(self.level.max_rights())
    }
}

/// Largest text field in a control message.
pub const MAX_CONTROL_TEXT: usize = 1024;

/// Control messages about access, sent as session data. Tags 0x01–0x1F belong to access
/// (this module); 0x20–0x3F are reserved for sessions and sharing, 0x40–0x5F for files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    /// First message of each side: a display name and the program version (informational).
    Hello {
        /// The device's name as its user set it.
        name: String,
        /// The program version.
        version: String,
    },
    /// The initiator asks for rights (the target decides, possibly after asking its user).
    AccessRequest {
        /// The rights asked for.
        rights: Rights,
    },
    /// The target's decision: the rights granted (empty means refused) and until when.
    AccessDecision {
        /// Granted rights.
        rights: Rights,
        /// End, seconds since the Unix epoch.
        expires_at: Option<u64>,
    },
    /// The target changed the rights of a running connection (takes effect immediately).
    RightsChanged {
        /// New rights.
        rights: Rights,
        /// New end.
        expires_at: Option<u64>,
    },
    /// The target revoked access; the session closes.
    Revoked,
}

impl Control {
    /// Encodes the message.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        let opt = |w: &mut Writer, v: &Option<u64>| {
            match v {
                Some(t) => w.u8(1).u64(*t),
                None => w.u8(0),
            };
        };
        match self {
            Control::Hello { name, version } => {
                w.u8(0x01).str(name).str(version);
            }
            Control::AccessRequest { rights } => {
                w.u8(0x02).u8(rights.bits());
            }
            Control::AccessDecision { rights, expires_at } => {
                w.u8(0x03).u8(rights.bits());
                opt(&mut w, expires_at);
            }
            Control::RightsChanged { rights, expires_at } => {
                w.u8(0x04).u8(rights.bits());
                opt(&mut w, expires_at);
            }
            Control::Revoked => {
                w.u8(0x05);
            }
        }
        w.finish()
    }

    /// Decodes a message; `Ok(None)` for a tag outside this module's range (another module's
    /// message), errors for anything malformed.
    pub fn decode(bytes: &[u8]) -> Result<Option<Self>> {
        let mut r = Reader::new(bytes);
        let tag = r.u8("control tag")?;
        if !(0x01..=0x1f).contains(&tag) {
            return Ok(None);
        }
        let rights = |r: &mut Reader<'_>| {
            Rights::from_bits(r.u8("rights")?).ok_or(Error::Malformed("rights"))
        };
        let opt = |r: &mut Reader<'_>| -> Result<Option<u64>> {
            match r.u8("expiry flag")? {
                0 => Ok(None),
                1 => Ok(Some(r.u64("expiry")?)),
                _ => Err(Error::Malformed("expiry flag")),
            }
        };
        let m = match tag {
            0x01 => Control::Hello {
                name: r.str(MAX_CONTROL_TEXT, "name")?.to_string(),
                version: r.str(MAX_CONTROL_TEXT, "version")?.to_string(),
            },
            0x02 => Control::AccessRequest {
                rights: rights(&mut r)?,
            },
            0x03 => Control::AccessDecision {
                rights: rights(&mut r)?,
                expires_at: opt(&mut r)?,
            },
            0x04 => Control::RightsChanged {
                rights: rights(&mut r)?,
                expires_at: opt(&mut r)?,
            },
            0x05 => Control::Revoked,
            _ => return Err(Error::Malformed("control tag")),
        };
        r.finish("control message")?;
        Ok(Some(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_clamp_rights() {
        let all = Grant {
            level: TrustLevel::Own,
            rights: Rights::ALL,
            expires_at: None,
        };
        assert_eq!(all.effective(0), Rights::ALL);
        let trusted = Grant {
            level: TrustLevel::Trusted,
            ..all
        };
        assert_eq!(trusted.effective(0), Rights::VIEW.union(Rights::TYPE));
        let guest = Grant {
            level: TrustLevel::Guest,
            expires_at: Some(100),
            ..all
        };
        // At most view and type; typing still needs the sharer's release (sharing).
        assert_eq!(guest.effective(99), Rights::VIEW.union(Rights::TYPE));
        assert_eq!(guest.effective(100), Rights::NONE);
        assert_eq!(
            Grant {
                expires_at: None,
                ..guest
            }
            .effective(0),
            Rights::NONE
        );
        assert!(TrustLevel::Guest.needs_confirmation() && !TrustLevel::Own.needs_confirmation());
        assert_eq!(Rights::from_bits(32), None);
    }

    #[test]
    fn control_round_trip() {
        for m in [
            Control::Hello {
                name: "laptop".into(),
                version: "2.0".into(),
            },
            Control::AccessRequest {
                rights: Rights::VIEW,
            },
            Control::AccessDecision {
                rights: Rights::NONE,
                expires_at: Some(5),
            },
            Control::RightsChanged {
                rights: Rights::ALL,
                expires_at: None,
            },
            Control::Revoked,
        ] {
            assert_eq!(Control::decode(&m.encode()), Ok(Some(m)));
        }
        assert_eq!(Control::decode(&[0x20, 1, 2]), Ok(None));
        assert!(Control::decode(&[0x02, 0xff]).is_err());
        assert!(Control::decode(&[0x05, 0]).is_err());
        assert!(Control::decode(&[]).is_err());
    }
}
