//! Protocol version and algorithm suites. Both go into the handshake transcript, so a change
//! by anybody in between makes the handshake fail; and a suite below the required level is
//! refused even when both sides would offer it (there is none today: the only suite is the
//! post-quantum hybrid one).

use crate::error::{Error, Result};

/// The protocol version of this build (first byte of every frame).
pub const PROTOCOL_VERSION: u8 = 1;

/// An algorithm suite: the whole set of algorithms of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Suite {
    /// KEM ML-KEM-1024 + FrodoKEM-1344-SHAKE + X25519 (all three always; n-component
    /// combiner, see [`crate::kem`]), device keys Ed25519 + ML-DSA-87, root keys
    /// SLH-DSA-SHA2-256s, AEAD ChaCha20-Poly1305 (256-bit), hash SHA-512, KDF HKDF-SHA-512,
    /// pairing CPace (ristretto255, SHA-512).
    MlKem1024FrodoKem1344X25519 = 0x0001,
}

/// The suites this build offers and accepts, strongest first.
pub const SUPPORTED_SUITES: &[Suite] = &[Suite::MlKem1024FrodoKem1344X25519];

impl Suite {
    /// The wire identifier.
    pub fn id(self) -> u16 {
        self as u16
    }

    /// The suite of a wire identifier, if this build knows and accepts it.
    pub fn from_id(id: u16) -> Option<Self> {
        match id {
            0x0001 => Some(Suite::MlKem1024FrodoKem1344X25519),
            _ => None,
        }
    }

    /// Short names of the algorithms, for the security status of a connection.
    pub fn describe(self) -> &'static str {
        match self {
            Suite::MlKem1024FrodoKem1344X25519 => "ML-KEM-1024+FrodoKEM-1344-SHAKE+X25519, Ed25519+ML-DSA-87, SLH-DSA-SHA2-256s, ChaCha20-Poly1305, HKDF-SHA-512",
        }
    }

    /// Whether the suite is post-quantum (every suite this build accepts is).
    pub fn is_post_quantum(self) -> bool {
        match self {
            Suite::MlKem1024FrodoKem1344X25519 => true,
        }
    }
}

/// Picks the suite for a connection from the peer's offer (in the peer's order of
/// preference): the first offered suite this build accepts. Unknown identifiers are skipped;
/// an offer without an acceptable suite is a downgrade and refused.
pub fn negotiate(offered: &[u16]) -> Result<Suite> {
    offered
        .iter()
        .find_map(|&id| Suite::from_id(id).filter(|s| SUPPORTED_SUITES.contains(s)))
        .ok_or(Error::Downgrade)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiation_refuses_unknown_and_empty_offers() {
        assert_eq!(negotiate(&[0x0001]), Ok(Suite::MlKem1024FrodoKem1344X25519));
        assert_eq!(
            negotiate(&[0x7777, 0x0001]),
            Ok(Suite::MlKem1024FrodoKem1344X25519)
        );
        assert_eq!(negotiate(&[]), Err(Error::Downgrade));
        assert_eq!(negotiate(&[0x0000, 0x0002]), Err(Error::Downgrade));
    }
}
