//! The relay's identity key: what Patina pins when a relay is registered. A hybrid Ed25519 +
//! ML-DSA-87 key of `patina_link::sign` (a signature is valid only when both halves verify).
//!
//! The relay signs its hello with it (`patina_link::relay::relay_hello`): the device's nonce,
//! the relay's challenge and, when the relay terminates TLS itself, a TLS exporter value of the
//! connection. The key says nothing about devices; it only lets a device check that it talks
//! to the relay it registered before it proves anything.

use patina_link::sign::{SigningKey, VerifyingKey, HYBRID_SEED_LEN};
use zeroize::Zeroizing;

pub const IDENTITY_FILE: &str = "identity.key";
const FILE_MAGIC: &[u8] = b"patina-relay identity v1\n";

pub struct Identity {
    key: SigningKey,
}

impl Identity {
    pub fn generate() -> Result<Self, String> {
        Ok(Self {
            key: SigningKey::generate().map_err(|e| format!("identity key: {e:?}"))?,
        })
    }

    /// The private key file: a label line, then the 64-byte seed.
    pub fn to_file(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(FILE_MAGIC.to_vec());
        out.extend_from_slice(self.key.seed());
        out
    }

    pub fn from_file(bytes: &[u8]) -> Result<Self, String> {
        let seed: &[u8; HYBRID_SEED_LEN] = bytes
            .strip_prefix(FILE_MAGIC)
            .and_then(|rest| rest.try_into().ok())
            .ok_or("identity key file is damaged")?;
        Ok(Self {
            key: SigningKey::from_seed(seed),
        })
    }

    pub fn key(&self) -> &SigningKey {
        &self.key
    }

    pub fn fingerprint(&self) -> String {
        fingerprint(&self.key.verifying_key())
    }
}

/// What a user compares and Patina pins: SHA-384 of the public key, the first 32 bytes in
/// groups of four hex digits.
pub fn fingerprint(public: &VerifyingKey) -> String {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA384, public.as_bytes());
    digest.as_ref()[..32]
        .chunks(2)
        .map(crate::codes::hex)
        .collect::<Vec<_>>()
        .join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_file_round_trips_and_damage_is_noticed() {
        let id = Identity::generate().unwrap();
        let file = id.to_file();
        let back = Identity::from_file(&file).unwrap();
        assert_eq!(back.fingerprint(), id.fingerprint());
        assert!(Identity::from_file(&file[..file.len() - 1]).is_err());
        assert!(Identity::from_file(b"other").is_err());
        assert_eq!(id.fingerprint().len(), 16 * 4 + 15);
    }
}
