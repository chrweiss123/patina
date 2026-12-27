//! The hybrid key encapsulation mechanism: ML-KEM-1024 (FIPS 203) and X25519 (RFC 7748),
//! combined with the **UG framework** ("universal combiner with a nominal group") of
//! draft-irtf-cfrg-hybrid-kems-12, section 5.3.
//!
//! Instantiation (written out because the draft leaves these choices to the instance):
//!
//! - `KEM_PQ` = ML-KEM-1024 (libcrux-ml-kem, formally verified), `Group_T` = X25519
//!   (libcrux-curve25519, HACL*).
//! - `Nseed` = 32: the decapsulation key is a 32-byte seed. `PRG` = SHAKE256 with 96 bytes of
//!   output, split into the 64-byte ML-KEM seed `(d, z)` and the 32-byte X25519 scalar
//!   (`RandomScalar` is the identity; X25519 clamps).
//! - `KDF` = SHA3-256, `Label` = `b"PatinaLink-MLKEM1024-X25519-UG"` (suffix-free with every
//!   other label of the protocol).
//! - `ss_H = SHA3-256(ss_PQ || ss_T || ct_PQ || ct_T || ek_PQ || ek_T || Label)` (the
//!   `UniversalCombiner`): both shared secrets, both ciphertexts and both public keys go into
//!   the KDF, so the result is IND-CCA secure as long as *either* component is, without
//!   assuming the C2PRI property of ML-KEM.
//!
//! The X25519 shared secret is refused when it is all zero (a low-order point; RFC 7748,
//! section 6.1). ML-KEM encapsulation keys are checked with the FIPS 203 input check
//! (section 7.2) before use.

use zeroize::{Zeroize, Zeroizing};

use crate::error::{Error, Result};
use crate::primitives::{random_array, sha3_256, shake256};

/// Length of an ML-KEM-1024 encapsulation key.
pub const MLKEM_EK_LEN: usize = 1568;
/// Length of an ML-KEM-1024 ciphertext.
pub const MLKEM_CT_LEN: usize = 1568;
/// Length of an X25519 public key / ephemeral share.
pub const X25519_LEN: usize = 32;
/// Length of a hybrid public (encapsulation) key: `ek_PQ || ek_T`.
pub const KEM_PUBLIC_LEN: usize = MLKEM_EK_LEN + X25519_LEN;
/// Length of a hybrid ciphertext: `ct_PQ || ct_T`.
pub const KEM_CIPHERTEXT_LEN: usize = MLKEM_CT_LEN + X25519_LEN;
/// Length of the decapsulation key seed.
pub const KEM_SEED_LEN: usize = 32;
/// Length of the shared secret.
pub const KEM_SHARED_LEN: usize = 32;

const LABEL: &[u8] = b"PatinaLink-MLKEM1024-X25519-UG";
const X25519_BASE: [u8; 32] = {
    let mut b = [0u8; 32];
    b[0] = 9;
    b
};

/// A hybrid shared secret, wiped when dropped.
pub type SharedSecret = Zeroizing<[u8; KEM_SHARED_LEN]>;

/// A hybrid encapsulation key (public).
#[derive(Clone, PartialEq, Eq)]
pub struct KemPublicKey(Box<[u8; KEM_PUBLIC_LEN]>);

/// A hybrid ciphertext.
#[derive(Clone, PartialEq, Eq)]
pub struct KemCiphertext(Box<[u8; KEM_CIPHERTEXT_LEN]>);

/// A hybrid decapsulation key, kept as its 32-byte seed (the draft's "shared seed" key format,
/// which gives the MAL-BIND binding properties); the component keys are derived for each use
/// and wiped afterwards.
#[derive(Clone)]
pub struct KemSecretKey {
    seed: Zeroizing<[u8; KEM_SEED_LEN]>,
}

impl std::fmt::Debug for KemSecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KemSecretKey(..)")
    }
}

impl std::fmt::Debug for KemPublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KemPublicKey({:02x?}..)", &self.0[..4])
    }
}

impl std::fmt::Debug for KemCiphertext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KemCiphertext({:02x?}..)", &self.0[..4])
    }
}

/// `expandDecapsKeyG` of the draft: (ML-KEM key pair, X25519 scalar, X25519 public key).
struct Expanded {
    mlkem: libcrux_ml_kem::mlkem1024::MlKem1024KeyPair,
    x_secret: Zeroizing<[u8; 32]>,
    x_public: [u8; 32],
}

fn expand(seed: &[u8; KEM_SEED_LEN]) -> Expanded {
    let mut full: Zeroizing<[u8; 96]> = Zeroizing::new(shake256::<96>(seed));
    let mut seed_pq = [0u8; 64];
    seed_pq.copy_from_slice(&full[..64]);
    let mut x_secret = Zeroizing::new([0u8; 32]);
    x_secret.copy_from_slice(&full[64..]);
    full.zeroize();
    // libcrux wipes the seed it is given.
    let mlkem = libcrux_ml_kem::mlkem1024::generate_key_pair(seed_pq);
    let mut x_public = [0u8; 32];
    libcrux_curve25519::secret_to_public(&mut x_public, &x_secret);
    Expanded {
        mlkem,
        x_secret,
        x_public,
    }
}

fn combine(
    ss_pq: &[u8; 32],
    ss_t: &[u8; 32],
    ct: &[u8; KEM_CIPHERTEXT_LEN],
    ek: &[u8; KEM_PUBLIC_LEN],
) -> SharedSecret {
    // concat(ss_PQ, ss_T, ct_PQ, ct_T, ek_PQ, ek_T, Label); ct and ek are already in the
    // (PQ, T) order.
    let mut input = Zeroizing::new(Vec::with_capacity(
        64 + KEM_CIPHERTEXT_LEN + KEM_PUBLIC_LEN + LABEL.len(),
    ));
    input.extend_from_slice(ss_pq);
    input.extend_from_slice(ss_t);
    input.extend_from_slice(ct);
    input.extend_from_slice(ek);
    input.extend_from_slice(LABEL);
    Zeroizing::new(sha3_256(&input))
}

impl KemSecretKey {
    /// A new key from the operating system's random numbers.
    pub fn generate() -> Result<Self> {
        Ok(Self {
            seed: random_array::<KEM_SEED_LEN>()?,
        })
    }

    /// The key of a stored seed (`DeriveKeyPair`).
    pub fn from_seed(seed: &[u8; KEM_SEED_LEN]) -> Self {
        Self {
            seed: Zeroizing::new(*seed),
        }
    }

    /// The seed, for storing the key (in the keyring only).
    pub fn seed(&self) -> &[u8; KEM_SEED_LEN] {
        &self.seed
    }

    /// The matching encapsulation key (`DecapsToEncaps`).
    pub fn public_key(&self) -> KemPublicKey {
        let e = expand(&self.seed);
        let mut ek = Box::new([0u8; KEM_PUBLIC_LEN]);
        ek[..MLKEM_EK_LEN].copy_from_slice(e.mlkem.pk());
        ek[MLKEM_EK_LEN..].copy_from_slice(&e.x_public);
        KemPublicKey(ek)
    }

    /// `Decaps`: the shared secret of a ciphertext made for this key. ML-KEM rejects
    /// implicitly (a wrong ciphertext gives an unrelated secret); X25519 fails explicitly on a
    /// low-order share, which only depends on public data.
    pub fn decapsulate(&self, ct: &KemCiphertext) -> Result<SharedSecret> {
        let e = expand(&self.seed);
        let mut ct_pq = [0u8; MLKEM_CT_LEN];
        ct_pq.copy_from_slice(&ct.0[..MLKEM_CT_LEN]);
        let ct_pq = libcrux_ml_kem::mlkem1024::MlKem1024Ciphertext::from(ct_pq);
        let ss_pq = Zeroizing::new(libcrux_ml_kem::mlkem1024::decapsulate(
            e.mlkem.private_key(),
            &ct_pq,
        ));
        let mut ct_t = [0u8; 32];
        ct_t.copy_from_slice(&ct.0[MLKEM_CT_LEN..]);
        let mut ss_t = Zeroizing::new([0u8; 32]);
        libcrux_curve25519::ecdh(&mut ss_t, &ct_t, &e.x_secret)
            .map_err(|_| Error::Crypto("X25519 share"))?;
        let mut ek = [0u8; KEM_PUBLIC_LEN];
        ek[..MLKEM_EK_LEN].copy_from_slice(e.mlkem.pk());
        ek[MLKEM_EK_LEN..].copy_from_slice(&e.x_public);
        Ok(combine(&ss_pq, &ss_t, &ct.0, &ek))
    }
}

impl KemPublicKey {
    /// Parses and checks an encapsulation key: the FIPS 203 modulus check of the ML-KEM part.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; KEM_PUBLIC_LEN] = bytes
            .try_into()
            .map_err(|_| Error::Malformed("KEM public key"))?;
        let mut pq = [0u8; MLKEM_EK_LEN];
        pq.copy_from_slice(&arr[..MLKEM_EK_LEN]);
        if !libcrux_ml_kem::mlkem1024::validate_public_key(&pq.into()) {
            return Err(Error::Crypto("ML-KEM public key"));
        }
        Ok(Self(Box::new(arr)))
    }

    /// The encoding `ek_PQ || ek_T`.
    pub fn as_bytes(&self) -> &[u8; KEM_PUBLIC_LEN] {
        &self.0
    }

    /// `Encaps` with fresh randomness: a ciphertext for the holder of the secret key, and the
    /// shared secret.
    pub fn encapsulate(&self) -> Result<(KemCiphertext, SharedSecret)> {
        let r = random_array::<64>()?;
        self.encapsulate_derand(&r)
    }

    /// `Encaps` with given randomness (32 bytes for ML-KEM, 32 for the X25519 ephemeral
    /// scalar). Only for known-answer tests; never reuse randomness.
    pub fn encapsulate_derand(
        &self,
        randomness: &[u8; 64],
    ) -> Result<(KemCiphertext, SharedSecret)> {
        let mut pq = [0u8; MLKEM_EK_LEN];
        pq.copy_from_slice(&self.0[..MLKEM_EK_LEN]);
        let pq = libcrux_ml_kem::mlkem1024::MlKem1024PublicKey::from(pq);
        let mut r_pq = [0u8; 32];
        r_pq.copy_from_slice(&randomness[..32]);
        let (ct_pq, ss_pq) = libcrux_ml_kem::mlkem1024::encapsulate(&pq, r_pq);
        let ss_pq = Zeroizing::new(ss_pq);
        let mut sk_e = Zeroizing::new([0u8; 32]);
        sk_e.copy_from_slice(&randomness[32..]);
        let mut ct_t = [0u8; 32];
        libcrux_curve25519::secret_to_public(&mut ct_t, &sk_e);
        let mut ek_t = [0u8; 32];
        ek_t.copy_from_slice(&self.0[MLKEM_EK_LEN..]);
        let mut ss_t = Zeroizing::new([0u8; 32]);
        libcrux_curve25519::ecdh(&mut ss_t, &ek_t, &sk_e)
            .map_err(|_| Error::Crypto("X25519 public key"))?;
        let mut ct = Box::new([0u8; KEM_CIPHERTEXT_LEN]);
        ct[..MLKEM_CT_LEN].copy_from_slice(ct_pq.as_slice());
        ct[MLKEM_CT_LEN..].copy_from_slice(&ct_t);
        let ss = combine(&ss_pq, &ss_t, &ct, &self.0);
        Ok((KemCiphertext(ct), ss))
    }
}

impl KemCiphertext {
    /// Parses a ciphertext (only the length is checked; ML-KEM rejects implicitly).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; KEM_CIPHERTEXT_LEN] = bytes
            .try_into()
            .map_err(|_| Error::Malformed("KEM ciphertext"))?;
        Ok(Self(Box::new(arr)))
    }

    /// The encoding `ct_PQ || ct_T`.
    pub fn as_bytes(&self) -> &[u8; KEM_CIPHERTEXT_LEN] {
        &self.0
    }
}

/// The X25519 base point, for the known-answer tests of RFC 7748.
#[doc(hidden)]
pub fn x25519(scalar: &[u8; 32], point: &[u8; 32]) -> Result<[u8; 32]> {
    let mut out = [0u8; 32];
    if point == &X25519_BASE {
        libcrux_curve25519::secret_to_public(&mut out, scalar);
        return Ok(out);
    }
    libcrux_curve25519::ecdh(&mut out, point, scalar).map_err(|_| Error::Crypto("X25519"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encapsulate_decapsulate() {
        let sk = KemSecretKey::generate().unwrap();
        let pk = sk.public_key();
        let (ct, ss) = pk.encapsulate().unwrap();
        assert_eq!(*sk.decapsulate(&ct).unwrap(), *ss);
        // Another key gets another secret (ML-KEM's implicit rejection).
        let other = KemSecretKey::generate().unwrap();
        assert_ne!(*other.decapsulate(&ct).unwrap(), *ss);
        // Same seed, same key.
        assert!(KemSecretKey::from_seed(sk.seed()).public_key() == pk);
    }

    #[test]
    fn every_part_feeds_the_combiner() {
        let sk = KemSecretKey::from_seed(&[7u8; 32]);
        let pk = sk.public_key();
        let (ct, ss) = pk.encapsulate_derand(&[3u8; 64]).unwrap();
        // Flipping a byte of the X25519 share or of the ML-KEM ciphertext changes the secret.
        for i in [0, MLKEM_CT_LEN - 1, MLKEM_CT_LEN, KEM_CIPHERTEXT_LEN - 1] {
            let mut bad = ct.as_bytes().to_vec();
            bad[i] ^= 1;
            let bad = KemCiphertext::from_bytes(&bad).unwrap();
            if let Ok(s) = sk.decapsulate(&bad) {
                assert_ne!(*s, *ss, "byte {i}");
            }
        }
    }

    #[test]
    fn low_order_x25519_share_is_refused() {
        let sk = KemSecretKey::generate().unwrap();
        let (ct, _) = sk.public_key().encapsulate().unwrap();
        let mut bad = ct.as_bytes().to_vec();
        bad[MLKEM_CT_LEN..].fill(0);
        assert!(sk
            .decapsulate(&KemCiphertext::from_bytes(&bad).unwrap())
            .is_err());
        let mut pk = sk.public_key().as_bytes().to_vec();
        pk[MLKEM_EK_LEN..].fill(0);
        let pk = KemPublicKey::from_bytes(&pk).unwrap();
        assert!(pk.encapsulate().is_err());
    }

    #[test]
    fn invalid_mlkem_key_is_refused() {
        // Coefficients of 0xFFF are above the modulus q = 3329.
        let mut pk = KemSecretKey::generate()
            .unwrap()
            .public_key()
            .as_bytes()
            .to_vec();
        pk[..3].fill(0xff);
        assert!(KemPublicKey::from_bytes(&pk).is_err());
        assert!(KemPublicKey::from_bytes(&pk[1..]).is_err());
    }
}
