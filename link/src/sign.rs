//! Signatures.
//!
//! - **Device key**: a hybrid of Ed25519 (RFC 8032, libcrux / HACL*) and ML-DSA-87 (FIPS 204,
//!   libcrux, formally verified). A signature is valid only when *both* verify. The two are
//!   bound the way the composite signatures of draft-ietf-lamps-pq-composite-sigs (section
//!   "Composite ML-DSA") bind them: both sign
//!   `M' = Prefix || Label || len(ctx) || ctx || SHA-512(M)`, ML-DSA additionally with the label
//!   as its context string. `Prefix` is the draft's `"CompositeAlgorithmSignatures2025"`,
//!   `Label` is `"PATINA-MLDSA87-Ed25519-SHA512"` (the draft registers ML-DSA-87 only with
//!   Ed448 / P-384 / P-521; Ed25519 keeps the classical part on the verified HACL* code).
//!   ML-DSA signs hedged (fresh randomness, FIPS 204 section 3.4).
//! - **Root key**: SLH-DSA-SHA2-256s (FIPS 205; RustCrypto `slh-dsa`), a stateless hash-based
//!   signature that relies on nothing but SHA-2. Each device has one; it signs the device key
//!   and every rotation of it. Signing takes about a second, so it is used only for those rare
//!   certificates, never per connection.
//!
//! Secret keys are kept as seeds in [`Zeroizing`] buffers; the expanded keys exist only during
//! a signing operation and are wiped afterwards.

use slh_dsa::Sha2_256s;
use zeroize::{Zeroize, Zeroizing};

use crate::error::{Error, Result};
use crate::primitives::{random_array, sha512};

/// Length of an Ed25519 public key.
pub const ED25519_PUBLIC_LEN: usize = 32;
/// Length of an Ed25519 signature.
pub const ED25519_SIG_LEN: usize = 64;
/// Length of an ML-DSA-87 verification key.
pub const MLDSA_PUBLIC_LEN: usize = 2592;
/// Length of an ML-DSA-87 signature.
pub const MLDSA_SIG_LEN: usize = 4627;
/// Length of a hybrid verifying key.
pub const HYBRID_PUBLIC_LEN: usize = ED25519_PUBLIC_LEN + MLDSA_PUBLIC_LEN;
/// Length of a hybrid signature.
pub const HYBRID_SIG_LEN: usize = ED25519_SIG_LEN + MLDSA_SIG_LEN;
/// Length of the seed of a hybrid signing key (Ed25519 seed || ML-DSA seed).
pub const HYBRID_SEED_LEN: usize = 64;
/// Length of an SLH-DSA-SHA2-256s public key.
pub const ROOT_PUBLIC_LEN: usize = 64;
/// Length of an SLH-DSA-SHA2-256s signature.
pub const ROOT_SIG_LEN: usize = 29792;
/// Length of the seeds of a root key (SK.seed || SK.prf || PK.seed).
pub const ROOT_SEED_LEN: usize = 96;

const COMPOSITE_PREFIX: &[u8] = b"CompositeAlgorithmSignatures2025";
const COMPOSITE_LABEL: &[u8] = b"PATINA-MLDSA87-Ed25519-SHA512";

/// A hybrid signing key (Ed25519 + ML-DSA-87).
#[derive(Clone)]
pub struct SigningKey {
    seed: Zeroizing<[u8; HYBRID_SEED_LEN]>,
}

/// A hybrid verifying key.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifyingKey(Box<[u8; HYBRID_PUBLIC_LEN]>);

/// A hybrid signature.
#[derive(Clone, PartialEq, Eq)]
pub struct Signature(Box<[u8; HYBRID_SIG_LEN]>);

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SigningKey(..)")
    }
}

impl std::fmt::Debug for VerifyingKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "VerifyingKey({:02x?}..)", &self.0[..4])
    }
}

impl std::fmt::Debug for Signature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Signature(..)")
    }
}

/// `M'` of the composite construction.
fn composite_message(context: &[u8], message: &[u8]) -> Result<Vec<u8>> {
    let ctx_len = u8::try_from(context.len()).map_err(|_| Error::Malformed("signature context"))?;
    let mut m =
        Vec::with_capacity(COMPOSITE_PREFIX.len() + COMPOSITE_LABEL.len() + 1 + context.len() + 64);
    m.extend_from_slice(COMPOSITE_PREFIX);
    m.extend_from_slice(COMPOSITE_LABEL);
    m.push(ctx_len);
    m.extend_from_slice(context);
    m.extend_from_slice(&sha512(message));
    Ok(m)
}

impl SigningKey {
    /// A new key from the operating system's random numbers.
    pub fn generate() -> Result<Self> {
        Ok(Self {
            seed: random_array::<HYBRID_SEED_LEN>()?,
        })
    }

    /// The key of a stored seed.
    pub fn from_seed(seed: &[u8; HYBRID_SEED_LEN]) -> Self {
        Self {
            seed: Zeroizing::new(*seed),
        }
    }

    /// The seed, for storing the key (in the keyring only).
    pub fn seed(&self) -> &[u8; HYBRID_SEED_LEN] {
        &self.seed
    }

    fn ed_seed(&self) -> Zeroizing<[u8; 32]> {
        let mut s = Zeroizing::new([0u8; 32]);
        s.copy_from_slice(&self.seed[..32]);
        s
    }

    fn mldsa_keypair(&self) -> libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair {
        let mut s = [0u8; 32];
        s.copy_from_slice(&self.seed[32..]);
        let kp = libcrux_ml_dsa::ml_dsa_87::generate_key_pair(s);
        s.zeroize();
        kp
    }

    /// The verifying key.
    pub fn verifying_key(&self) -> VerifyingKey {
        let mut vk = Box::new([0u8; HYBRID_PUBLIC_LEN]);
        let mut ed = [0u8; 32];
        libcrux_ed25519::secret_to_public(&mut ed, &self.ed_seed());
        vk[..32].copy_from_slice(&ed);
        let mut kp = self.mldsa_keypair();
        vk[32..].copy_from_slice(kp.verification_key.as_slice());
        kp.signing_key.as_mut_slice().zeroize();
        VerifyingKey(vk)
    }

    /// Signs `message` under the domain-separation `context` (at most 255 bytes).
    pub fn sign(&self, context: &[u8], message: &[u8]) -> Result<Signature> {
        let m = composite_message(context, message)?;
        let ed = libcrux_ed25519::sign(&m, &self.ed_seed())
            .map_err(|_| Error::Crypto("Ed25519 sign"))?;
        let mut kp = self.mldsa_keypair();
        let rnd = random_array::<32>()?;
        let ml = libcrux_ml_dsa::ml_dsa_87::sign(&kp.signing_key, &m, COMPOSITE_LABEL, *rnd);
        kp.signing_key.as_mut_slice().zeroize();
        let ml = ml.map_err(|_| Error::Crypto("ML-DSA sign"))?;
        let mut sig = Box::new([0u8; HYBRID_SIG_LEN]);
        sig[..64].copy_from_slice(&ed);
        sig[64..].copy_from_slice(ml.as_slice());
        Ok(Signature(sig))
    }
}

impl VerifyingKey {
    /// Parses a verifying key.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; HYBRID_PUBLIC_LEN] = bytes
            .try_into()
            .map_err(|_| Error::Malformed("verifying key"))?;
        Ok(Self(Box::new(arr)))
    }

    /// The encoding: Ed25519 key || ML-DSA-87 key.
    pub fn as_bytes(&self) -> &[u8; HYBRID_PUBLIC_LEN] {
        &self.0
    }

    /// Verifies: both the Ed25519 and the ML-DSA-87 signature must be valid.
    pub fn verify(&self, context: &[u8], message: &[u8], sig: &Signature) -> Result<()> {
        let m = composite_message(context, message)?;
        let mut ed_pk = [0u8; 32];
        ed_pk.copy_from_slice(&self.0[..32]);
        let mut ed_sig = [0u8; 64];
        ed_sig.copy_from_slice(&sig.0[..64]);
        let ed_ok = libcrux_ed25519::verify(&m, &ed_pk, &ed_sig).is_ok();
        let mut ml_pk = [0u8; MLDSA_PUBLIC_LEN];
        ml_pk.copy_from_slice(&self.0[32..]);
        let mut ml_sig = [0u8; MLDSA_SIG_LEN];
        ml_sig.copy_from_slice(&sig.0[64..]);
        let ml_ok = libcrux_ml_dsa::ml_dsa_87::verify(
            &libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(ml_pk),
            &m,
            COMPOSITE_LABEL,
            &libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature::new(ml_sig),
        )
        .is_ok();
        if ed_ok && ml_ok {
            Ok(())
        } else {
            Err(Error::BadSignature)
        }
    }
}

impl Signature {
    /// Parses a signature (only the length; validity is checked by `verify`).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; HYBRID_SIG_LEN] = bytes
            .try_into()
            .map_err(|_| Error::Malformed("signature"))?;
        Ok(Self(Box::new(arr)))
    }

    /// The encoding: Ed25519 signature || ML-DSA-87 signature.
    pub fn as_bytes(&self) -> &[u8; HYBRID_SIG_LEN] {
        &self.0
    }
}

/// The root key of a device (SLH-DSA-SHA2-256s).
#[derive(Clone)]
pub struct RootSigningKey {
    seed: Zeroizing<[u8; ROOT_SEED_LEN]>,
}

/// The public root key of a device; its hash is the device's fingerprint.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct RootVerifyingKey([u8; ROOT_PUBLIC_LEN]);

/// An SLH-DSA-SHA2-256s signature.
#[derive(Clone, PartialEq, Eq)]
pub struct RootSignature(Box<[u8; ROOT_SIG_LEN]>);

impl std::fmt::Debug for RootSigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RootSigningKey(..)")
    }
}

impl std::fmt::Debug for RootVerifyingKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RootVerifyingKey({:02x?}..)", &self.0[..4])
    }
}

impl std::fmt::Debug for RootSignature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RootSignature(..)")
    }
}

impl RootSigningKey {
    /// A new root key from the operating system's random numbers (FIPS 205 `slh_keygen`:
    /// the three seeds are drawn here and fed to `slh_keygen_internal`).
    pub fn generate() -> Result<Self> {
        Ok(Self {
            seed: random_array::<ROOT_SEED_LEN>()?,
        })
    }

    /// The key of stored seeds.
    pub fn from_seed(seed: &[u8; ROOT_SEED_LEN]) -> Self {
        Self {
            seed: Zeroizing::new(*seed),
        }
    }

    /// The seeds, for storing the key (in the keyring only).
    pub fn seed(&self) -> &[u8; ROOT_SEED_LEN] {
        &self.seed
    }

    fn key(&self) -> slh_dsa::SigningKey<Sha2_256s> {
        // The slh-dsa signing key wipes itself when dropped.
        slh_dsa::SigningKey::<Sha2_256s>::slh_keygen_internal(
            &self.seed[..32],
            &self.seed[32..64],
            &self.seed[64..],
        )
    }

    /// The public root key.
    pub fn verifying_key(&self) -> RootVerifyingKey {
        let vk = self.key().as_ref().to_bytes();
        let mut out = [0u8; ROOT_PUBLIC_LEN];
        out.copy_from_slice(&vk);
        RootVerifyingKey(out)
    }

    /// Signs (hedged: FIPS 205 `slh_sign` with fresh `opt_rand` and a context string).
    /// Slow – about a second even optimised – so only for certificates.
    pub fn sign(&self, context: &[u8], message: &[u8]) -> Result<RootSignature> {
        let rnd = random_array::<32>()?;
        let sig = self
            .key()
            .try_sign_with_context(message, context, Some(rnd.as_ref()))
            .map_err(|_| Error::Crypto("SLH-DSA sign"))?;
        let mut out = Box::new([0u8; ROOT_SIG_LEN]);
        out.copy_from_slice(&sig.to_bytes());
        Ok(RootSignature(out))
    }
}

impl RootVerifyingKey {
    /// Parses a public root key.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Ok(Self(
            bytes.try_into().map_err(|_| Error::Malformed("root key"))?,
        ))
    }

    /// The encoding (PK.seed || PK.root).
    pub fn as_bytes(&self) -> &[u8; ROOT_PUBLIC_LEN] {
        &self.0
    }

    /// Verifies a root signature (FIPS 205 `slh_verify` with the context string).
    pub fn verify(&self, context: &[u8], message: &[u8], sig: &RootSignature) -> Result<()> {
        let vk = slh_dsa::VerifyingKey::<Sha2_256s>::try_from(&self.0[..])
            .map_err(|_| Error::BadSignature)?;
        let sig = slh_dsa::Signature::<Sha2_256s>::try_from(&sig.0[..])
            .map_err(|_| Error::BadSignature)?;
        vk.try_verify_with_context(message, context, &sig)
            .map_err(|_| Error::BadSignature)
    }
}

impl RootSignature {
    /// Parses a root signature (only the length).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; ROOT_SIG_LEN] = bytes
            .try_into()
            .map_err(|_| Error::Malformed("root signature"))?;
        Ok(Self(Box::new(arr)))
    }

    /// The encoding.
    pub fn as_bytes(&self) -> &[u8; ROOT_SIG_LEN] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_sign_verify_and_both_halves_count() {
        let sk = SigningKey::generate().unwrap();
        let vk = sk.verifying_key();
        let sig = sk.sign(b"ctx", b"message").unwrap();
        vk.verify(b"ctx", b"message", &sig).unwrap();
        assert_eq!(
            vk.verify(b"ctx2", b"message", &sig),
            Err(Error::BadSignature)
        );
        assert_eq!(
            vk.verify(b"ctx", b"messagf", &sig),
            Err(Error::BadSignature)
        );
        // Breaking only the Ed25519 half or only the ML-DSA half fails.
        for i in [0, 63, 64, HYBRID_SIG_LEN - 1] {
            let mut bad = sig.as_bytes().to_vec();
            bad[i] ^= 1;
            let bad = Signature::from_bytes(&bad).unwrap();
            assert_eq!(
                vk.verify(b"ctx", b"message", &bad),
                Err(Error::BadSignature),
                "byte {i}"
            );
        }
        assert!(SigningKey::from_seed(sk.seed()).verifying_key() == vk);
    }

    #[test]
    fn another_key_context_or_signature_never_verifies() {
        let a = SigningKey::from_seed(&[1; HYBRID_SEED_LEN]);
        let b = SigningKey::from_seed(&[2; HYBRID_SEED_LEN]);
        let sig = a.sign(b"ctx", b"message").unwrap();
        assert_eq!(
            b.verifying_key().verify(b"ctx", b"message", &sig),
            Err(Error::BadSignature)
        );
        // Each half valid on its own is not enough: the Ed25519 half of one signature with
        // the ML-DSA half of another over a different message.
        let other = a.sign(b"ctx", b"other message").unwrap();
        let mut mixed = sig.as_bytes().to_vec();
        mixed[64..].copy_from_slice(&other.as_bytes()[64..]);
        let mixed = Signature::from_bytes(&mixed).unwrap();
        assert_eq!(
            a.verifying_key().verify(b"ctx", b"message", &mixed),
            Err(Error::BadSignature)
        );
        let mut mixed = other.as_bytes().to_vec();
        mixed[..64].copy_from_slice(&sig.as_bytes()[..64]);
        let mixed = Signature::from_bytes(&mixed).unwrap();
        assert_eq!(
            a.verifying_key().verify(b"ctx", b"other message", &mixed),
            Err(Error::BadSignature)
        );
        // Context and message cannot trade bytes (the context is length-prefixed).
        let s = a.sign(b"ab", b"c").unwrap();
        assert!(a.verifying_key().verify(b"a", b"bc", &s).is_err());
        // Every signature is fresh (ML-DSA signs hedged) but verifies.
        let again = a.sign(b"ctx", b"message").unwrap();
        assert!(again != sig);
        a.verifying_key()
            .verify(b"ctx", b"message", &again)
            .unwrap();
    }

    #[test]
    fn contexts_above_255_bytes_and_wrong_lengths_are_refused() {
        let sk = SigningKey::from_seed(&[4; HYBRID_SEED_LEN]);
        let vk = sk.verifying_key();
        assert!(sk.sign(&[0; 255], b"m").is_ok());
        assert!(sk.sign(&[0; 256], b"m").is_err());
        let sig = sk.sign(b"", b"").unwrap();
        vk.verify(b"", b"", &sig).unwrap();
        assert!(vk.verify(&[0; 256], b"", &sig).is_err());
        let bytes = sig.as_bytes();
        assert!(Signature::from_bytes(&bytes[..HYBRID_SIG_LEN - 1]).is_err());
        assert!(Signature::from_bytes(&[bytes.as_slice(), &[0]].concat()).is_err());
        let key = vk.as_bytes();
        assert!(VerifyingKey::from_bytes(&key[..HYBRID_PUBLIC_LEN - 1]).is_err());
        assert!(VerifyingKey::from_bytes(&[key.as_slice(), &[0]].concat()).is_err());
        assert!(VerifyingKey::from_bytes(&key[..]).unwrap() == vk);
    }

    /// The expanded root key (SLH-DSA's SK.seed and SK.prf) is wiped when dropped, as the module
    /// promises; slh-dsa does that only with its `zeroize` feature.
    #[test]
    fn expanded_root_key_wipes_itself() {
        fn wipes_on_drop<T: zeroize::ZeroizeOnDrop>(_: &T) {}
        wipes_on_drop(&RootSigningKey::from_seed(&[3; ROOT_SEED_LEN]).key());
    }

    #[test]
    fn root_sign_verify() {
        let sk = RootSigningKey::generate().unwrap();
        let vk = sk.verifying_key();
        let sig = sk.sign(b"ctx", b"cert").unwrap();
        vk.verify(b"ctx", b"cert", &sig).unwrap();
        assert!(vk.verify(b"ctx", b"cerT", &sig).is_err());
        assert!(vk.verify(b"other", b"cert", &sig).is_err());
    }
}
