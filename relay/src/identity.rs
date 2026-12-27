//! The relay's identity key: what Patina pins when a relay is registered. A hybrid of Ed25519
//! and ML-DSA-87; a signature is valid only when both halves verify, so it holds as long as
//! either scheme does.
//!
//! The relay signs its hello with it (see `wire::hello_transcript`): the client's nonce, the
//! relay's nonce and, when the relay terminates TLS itself, a TLS exporter value of the
//! connection. The key says nothing about devices; it only lets a device check that it talks
//! to the relay it registered before it hands over its access key.

use aws_lc_rs::signature::{
    Ed25519KeyPair, KeyPair, PqdsaKeyPair, UnparsedPublicKey, ED25519, ML_DSA_87, ML_DSA_87_SIGNING,
};
use zeroize::Zeroizing;

const ED_PUBLIC: usize = 32;
const ED_SIG: usize = 64;
pub const IDENTITY_FILE: &str = "identity.key";
const FILE_MAGIC: &[u8] = b"patina-relay identity v1\n";
/// Signed messages start with this, so the key never signs anything another protocol could
/// take for its own.
const SIGN_LABEL: &[u8] = b"patina-relay identity signature v1\0";

pub struct Identity {
    ed: Ed25519KeyPair,
    pq: PqdsaKeyPair,
}

impl Identity {
    pub fn generate() -> Result<Self, String> {
        Ok(Self {
            ed: Ed25519KeyPair::generate().map_err(|_| "Ed25519 key generation failed")?,
            pq: PqdsaKeyPair::generate(&ML_DSA_87_SIGNING)
                .map_err(|_| "ML-DSA-87 key generation failed")?,
        })
    }

    /// The private key file: a label, then both PKCS#8 documents with a length in front.
    pub fn to_file(&self) -> Result<Zeroizing<Vec<u8>>, String> {
        let ed = self.ed.to_pkcs8().map_err(|_| "Ed25519 export failed")?;
        let pq = self
            .pq
            .to_pkcs8v1()
            .map_err(|_| "ML-DSA-87 export failed")?;
        let mut out = Zeroizing::new(FILE_MAGIC.to_vec());
        for doc in [ed.as_ref(), pq.as_ref()] {
            let doc: &[u8] = doc;
            out.extend_from_slice(&u32::try_from(doc.len()).unwrap_or(0).to_be_bytes());
            out.extend_from_slice(doc);
        }
        Ok(out)
    }

    pub fn from_file(bytes: &[u8]) -> Result<Self, String> {
        let bad = || "identity key file is damaged".to_string();
        let mut rest = bytes.strip_prefix(FILE_MAGIC).ok_or_else(bad)?;
        let mut docs = Vec::new();
        for _ in 0..2 {
            let (len, tail) = rest.split_first_chunk::<4>().ok_or_else(bad)?;
            let len = u32::from_be_bytes(*len) as usize;
            if tail.len() < len {
                return Err(bad());
            }
            let (doc, tail) = tail.split_at(len);
            docs.push(doc);
            rest = tail;
        }
        if !rest.is_empty() {
            return Err(bad());
        }
        Ok(Self {
            ed: Ed25519KeyPair::from_pkcs8(docs[0]).map_err(|_| bad())?,
            pq: PqdsaKeyPair::from_pkcs8(&ML_DSA_87_SIGNING, docs[1]).map_err(|_| bad())?,
        })
    }

    /// Ed25519 public key (32 bytes), then the ML-DSA-87 public key (2592 bytes).
    pub fn public(&self) -> Vec<u8> {
        let mut out = self.ed.public_key().as_ref().to_vec();
        out.extend_from_slice(self.pq.public_key().as_ref());
        out
    }

    /// Ed25519 signature (64 bytes), then the ML-DSA-87 signature, both over the label and
    /// `message`.
    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        let labelled = [SIGN_LABEL, message].concat();
        let mut out = self.ed.sign(&labelled).as_ref().to_vec();
        let mut pq = vec![0u8; ML_DSA_87_SIGNING.signature_len()];
        let n = self.pq.sign(&labelled, &mut pq).expect("ML-DSA-87 signing");
        out.extend_from_slice(&pq[..n]);
        out
    }

    pub fn fingerprint(&self) -> String {
        fingerprint(&self.public())
    }
}

/// Whether `signature` over `message` is valid for the hybrid `public` key: both halves.
pub fn verify(public: &[u8], message: &[u8], signature: &[u8]) -> bool {
    if public.len() <= ED_PUBLIC || signature.len() <= ED_SIG {
        return false;
    }
    let labelled = [SIGN_LABEL, message].concat();
    let (ed_pub, pq_pub) = public.split_at(ED_PUBLIC);
    let (ed_sig, pq_sig) = signature.split_at(ED_SIG);
    let ed_ok = UnparsedPublicKey::new(&ED25519, ed_pub)
        .verify(&labelled, ed_sig)
        .is_ok();
    let pq_ok = UnparsedPublicKey::new(&ML_DSA_87, pq_pub)
        .verify(&labelled, pq_sig)
        .is_ok();
    ed_ok & pq_ok
}

/// What a user compares and Patina pins: SHA-384 of the public key, the first 32 bytes in
/// groups of four hex digits.
pub fn fingerprint(public: &[u8]) -> String {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA384, public);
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
    fn a_signature_needs_both_halves_and_the_right_message() {
        let id = Identity::generate().unwrap();
        let public = id.public();
        assert_eq!(public.len(), 32 + 2592);
        let sig = id.sign(b"hello");
        assert!(verify(&public, b"hello", &sig));
        assert!(!verify(&public, b"hellO", &sig));
        let mut broken_ed = sig.clone();
        broken_ed[0] ^= 1;
        assert!(!verify(&public, b"hello", &broken_ed));
        let mut broken_pq = sig.clone();
        *broken_pq.last_mut().unwrap() ^= 1;
        assert!(!verify(&public, b"hello", &broken_pq));
        assert!(!verify(&public, b"hello", &sig[..64]));
    }

    #[test]
    fn ed25519_verifies_the_rfc_8032_test_vector() {
        // RFC 8032, section 7.1, TEST 2: the one-byte message 0x72.
        let public = unhex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c");
        let sig = unhex(
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da\
             085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        );
        assert!(UnparsedPublicKey::new(&ED25519, &public)
            .verify(&[0x72], &sig)
            .is_ok());
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn the_key_file_round_trips_and_damage_is_noticed() {
        let id = Identity::generate().unwrap();
        let file = id.to_file().unwrap();
        let back = Identity::from_file(&file).unwrap();
        assert_eq!(back.public(), id.public());
        assert!(Identity::from_file(&file[..file.len() - 1]).is_err());
        assert!(Identity::from_file(b"other").is_err());
        assert_eq!(id.fingerprint().len(), 16 * 4 + 15);
    }
}
