//! The hybrid key encapsulation mechanism: **ML-KEM-1024** (FIPS 203), **FrodoKEM-1344-SHAKE**
//! (ISO/IEC 18033-2:2006/Amd 2:2026, the salted standard variant, not eFrodoKEM) and **X25519**
//! (RFC 7748), combined with the n-component KEM combiner of Giacon, Heuer and Poettering
//! ("KEM Combiners", PKC 2018) in its hash instantiation, which for two components is the
//! `UniversalCombiner` of the UG framework of draft-irtf-cfrg-hybrid-kems-12 (section 5.3).
//!
//! Instantiation (written out because the constructions leave these choices to the instance):
//!
//! - Components, in this order everywhere (keys, ciphertexts, randomness, combiner input):
//!   ML-KEM-1024 (libcrux-ml-kem, formally verified), FrodoKEM-1344-SHAKE (RustCrypto
//!   `frodo-kem`, checked against the official KATs), X25519 as a Diffie-Hellman KEM
//!   (libcrux-curve25519, HACL*): ciphertext = ephemeral share, shared secret = DH value.
//! - Decapsulation key = a 32-byte seed (the draft's "shared seed" key format, which gives
//!   the MAL-BIND binding properties). `PRG` = SHAKE256 with 208 bytes of output, split into
//!   the 64-byte ML-KEM seed `(d, z)`, the 112 bytes of FrodoKEM key generation randomness
//!   `(s, seedSE, z)` and the 32-byte X25519 scalar (X25519 clamps).
//! - `KDF` = SHA3-256, `Label` = `b"PatinaLink-MLKEM1024-FrodoKEM1344-X25519"` (suffix-free
//!   with every other label of the protocol).
//! - `ss = SHA3-256(ss_M || ss_F || ss_X || ct_M || ct_F || ct_X || ek_M || ek_F || ek_X ||
//!   Label)`: every shared secret, every ciphertext and every public key goes into the KDF.
//!   All parts have fixed lengths, so the concatenation is unambiguous. The result is
//!   IND-CCA secure as long as *any one* of the three components is (ML-KEM-1024 IND-CCA,
//!   FrodoKEM-1344 IND-CCA, or the strong Diffie-Hellman assumption on Curve25519), with
//!   SHA3-256 modelled as a random oracle; see `docs/protocol.md` for the reasoning.
//!
//! The X25519 shared secret is refused when it is all zero (a low-order point; RFC 7748,
//! section 6.1). ML-KEM encapsulation keys are checked with the FIPS 203 input check
//! (section 7.2) before use. A FrodoKEM key has no invalid encodings besides its length (the
//! matrix entries are taken modulo 2^16, the seed is arbitrary). ML-KEM and FrodoKEM reject
//! implicitly (a wrong ciphertext gives an unrelated secret).
//!
//! The expanded component keys are derived once per key and kept with the seed: a FrodoKEM
//! key generation costs as much as a decapsulation, and a responder tries up to two static keys
//! for every first handshake message.

use std::sync::Arc;

use frodo_kem::dynamic::{Algorithm, EncryptionKey as FrodoDynKey};
use frodo_kem::{Decapsulate, Decapsulator, FrodoKem1344Shake, KeyExport, KeyInit};
use zeroize::{Zeroize, Zeroizing};

use crate::error::{Error, Result};
use crate::primitives::{random_array, sha3_256, shake256};

/// Length of an ML-KEM-1024 encapsulation key.
pub const MLKEM_EK_LEN: usize = 1568;
/// Length of an ML-KEM-1024 ciphertext.
pub const MLKEM_CT_LEN: usize = 1568;
/// Length of a FrodoKEM-1344 encapsulation key.
pub const FRODO_EK_LEN: usize = 21_520;
/// Length of a FrodoKEM-1344 ciphertext (with its 64-byte salt).
pub const FRODO_CT_LEN: usize = 21_696;
/// Length of an X25519 public key / ephemeral share.
pub const X25519_LEN: usize = 32;
/// Length of a hybrid public (encapsulation) key: `ek_M || ek_F || ek_X`.
pub const KEM_PUBLIC_LEN: usize = MLKEM_EK_LEN + FRODO_EK_LEN + X25519_LEN;
/// Length of a hybrid ciphertext: `ct_M || ct_F || ct_X`.
pub const KEM_CIPHERTEXT_LEN: usize = MLKEM_CT_LEN + FRODO_CT_LEN + X25519_LEN;
/// Length of the decapsulation key seed.
pub const KEM_SEED_LEN: usize = 32;
/// Length of the shared secret.
pub const KEM_SHARED_LEN: usize = 32;
/// Length of the randomness of one encapsulation: ML-KEM `m` (32), FrodoKEM `mu` (32) and
/// `salt` (64), the X25519 ephemeral scalar (32).
pub const KEM_ENCAPS_RANDOMNESS_LEN: usize = 32 + FRODO_MU_LEN + FRODO_SALT_LEN + 32;

const FRODO_SEED_LEN: usize = 112;
const FRODO_MU_LEN: usize = 32;
const FRODO_SALT_LEN: usize = 64;
const EXPANDED_LEN: usize = 64 + FRODO_SEED_LEN + 32;
const CT_X: usize = MLKEM_CT_LEN + FRODO_CT_LEN;
const EK_X: usize = MLKEM_EK_LEN + FRODO_EK_LEN;

const LABEL: &[u8] = b"PatinaLink-MLKEM1024-FrodoKEM1344-X25519";
const X25519_BASE: [u8; 32] = {
    let mut b = [0u8; 32];
    b[0] = 9;
    b
};

type Frodo = FrodoKem1344Shake;
type FrodoSecret = frodo_kem::DecapsulationKey<Frodo>;

/// A hybrid shared secret, wiped when dropped.
pub type SharedSecret = Zeroizing<[u8; KEM_SHARED_LEN]>;

/// A hybrid encapsulation key (public).
#[derive(Clone, PartialEq, Eq)]
pub struct KemPublicKey(Box<[u8; KEM_PUBLIC_LEN]>);

/// A hybrid ciphertext.
#[derive(Clone, PartialEq, Eq)]
pub struct KemCiphertext(Box<[u8; KEM_CIPHERTEXT_LEN]>);

/// A hybrid decapsulation key, kept as its 32-byte seed (the draft's "shared seed" key format,
/// which gives the MAL-BIND binding properties) together with the component keys derived from
/// it once (every component wipes its secret key when dropped).
#[derive(Clone)]
pub struct KemSecretKey {
    seed: Zeroizing<[u8; KEM_SEED_LEN]>,
    keys: Arc<Expanded>,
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

/// `expandDecapsKey`: the three component key pairs and the hybrid public key.
struct Expanded {
    mlkem: libcrux_ml_kem::mlkem1024::MlKem1024KeyPair,
    frodo: FrodoSecret,
    x_secret: Zeroizing<[u8; 32]>,
    public: KemPublicKey,
}

fn expand(seed: &[u8; KEM_SEED_LEN]) -> Expanded {
    let mut full: Zeroizing<[u8; EXPANDED_LEN]> = Zeroizing::new(shake256::<EXPANDED_LEN>(seed));
    let mut seed_m = [0u8; 64];
    seed_m.copy_from_slice(&full[..64]);
    let mut seed_f = Zeroizing::new(frodo_kem::Key::<FrodoSecret>::default());
    seed_f.copy_from_slice(&full[64..64 + FRODO_SEED_LEN]);
    let mut x_secret = Zeroizing::new([0u8; 32]);
    x_secret.copy_from_slice(&full[64 + FRODO_SEED_LEN..]);
    full.zeroize();
    // libcrux wipes the copy of the seed it is given, frodo-kem keeps a wiped copy in its key;
    // our own copies are wiped here.
    let mlkem = libcrux_ml_kem::mlkem1024::generate_key_pair(seed_m);
    seed_m.zeroize();
    let frodo = FrodoSecret::new(&seed_f);
    let mut x_public = [0u8; 32];
    libcrux_curve25519::secret_to_public(&mut x_public, &x_secret);
    let mut ek = Box::new([0u8; KEM_PUBLIC_LEN]);
    ek[..MLKEM_EK_LEN].copy_from_slice(mlkem.pk());
    ek[MLKEM_EK_LEN..EK_X].copy_from_slice(&frodo.encapsulation_key().to_bytes());
    ek[EK_X..].copy_from_slice(&x_public);
    Expanded {
        mlkem,
        frodo,
        x_secret,
        public: KemPublicKey(ek),
    }
}

/// The combiner: `SHA3-256(ss_M || ss_F || ss_X || ct || ek || Label)`; `ct` and `ek` are
/// already in the component order.
fn combine(
    ss: [&[u8; 32]; 3],
    ct: &[u8; KEM_CIPHERTEXT_LEN],
    ek: &[u8; KEM_PUBLIC_LEN],
) -> SharedSecret {
    let mut input = Zeroizing::new(Vec::with_capacity(
        3 * 32 + KEM_CIPHERTEXT_LEN + KEM_PUBLIC_LEN + LABEL.len(),
    ));
    for s in ss {
        input.extend_from_slice(s);
    }
    input.extend_from_slice(ct);
    input.extend_from_slice(ek);
    input.extend_from_slice(LABEL);
    Zeroizing::new(sha3_256(&input))
}

impl KemSecretKey {
    /// A new key from the operating system's random numbers.
    pub fn generate() -> Result<Self> {
        Ok(Self::from_seed(&*random_array::<KEM_SEED_LEN>()?))
    }

    /// The key of a stored seed (`DeriveKeyPair`).
    pub fn from_seed(seed: &[u8; KEM_SEED_LEN]) -> Self {
        Self {
            seed: Zeroizing::new(*seed),
            keys: Arc::new(expand(seed)),
        }
    }

    /// The seed, for storing the key (in the keyring only).
    pub fn seed(&self) -> &[u8; KEM_SEED_LEN] {
        &self.seed
    }

    /// The matching encapsulation key (`DecapsToEncaps`).
    pub fn public_key(&self) -> KemPublicKey {
        self.keys.public.clone()
    }

    /// `Decaps`: the shared secret of a ciphertext made for this key. ML-KEM and FrodoKEM
    /// reject implicitly (a wrong ciphertext gives an unrelated secret); X25519 fails
    /// explicitly on a low-order share, which only depends on public data.
    pub fn decapsulate(&self, ct: &KemCiphertext) -> Result<SharedSecret> {
        let k = &self.keys;
        let mut ct_m = [0u8; MLKEM_CT_LEN];
        ct_m.copy_from_slice(&ct.0[..MLKEM_CT_LEN]);
        let ct_m = libcrux_ml_kem::mlkem1024::MlKem1024Ciphertext::from(ct_m);
        let ss_m = Zeroizing::new(libcrux_ml_kem::mlkem1024::decapsulate(
            k.mlkem.private_key(),
            &ct_m,
        ));
        let ct_f = frodo_kem::Ciphertext::<Frodo>::try_from(&ct.0[MLKEM_CT_LEN..CT_X])
            .map_err(|_| Error::Malformed("FrodoKEM ciphertext"))?;
        let mut ss_f = Zeroizing::new([0u8; 32]);
        ss_f.copy_from_slice(&Zeroizing::new(k.frodo.decapsulate(&ct_f)));
        let mut ct_x = [0u8; 32];
        ct_x.copy_from_slice(&ct.0[CT_X..]);
        let mut ss_x = Zeroizing::new([0u8; 32]);
        libcrux_curve25519::ecdh(&mut ss_x, &ct_x, &k.x_secret)
            .map_err(|_| Error::Crypto("X25519 share"))?;
        Ok(combine([&ss_m, &ss_f, &ss_x], &ct.0, &k.public.0))
    }
}

impl KemPublicKey {
    /// Parses and checks an encapsulation key: exactly the three components (anything else is
    /// refused: no component may be missing), and the FIPS 203 modulus check of the ML-KEM part.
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

    /// The encoding `ek_M || ek_F || ek_X`.
    pub fn as_bytes(&self) -> &[u8; KEM_PUBLIC_LEN] {
        &self.0
    }

    /// `Encaps` with fresh randomness: a ciphertext for the holder of the secret key, and the
    /// shared secret.
    pub fn encapsulate(&self) -> Result<(KemCiphertext, SharedSecret)> {
        let r = random_array::<KEM_ENCAPS_RANDOMNESS_LEN>()?;
        self.encapsulate_derand(&r)
    }

    /// `Encaps` with given randomness: ML-KEM `m` (32 bytes), FrodoKEM `mu` (32) and `salt`
    /// (64), the X25519 ephemeral scalar (32). Only for known-answer tests; never reuse
    /// randomness.
    pub fn encapsulate_derand(
        &self,
        randomness: &[u8; KEM_ENCAPS_RANDOMNESS_LEN],
    ) -> Result<(KemCiphertext, SharedSecret)> {
        let (r_m, rest) = randomness.split_at(32);
        let (mu, rest) = rest.split_at(FRODO_MU_LEN);
        let (salt, r_x) = rest.split_at(FRODO_SALT_LEN);

        let mut pq = [0u8; MLKEM_EK_LEN];
        pq.copy_from_slice(&self.0[..MLKEM_EK_LEN]);
        let pq = libcrux_ml_kem::mlkem1024::MlKem1024PublicKey::from(pq);
        let mut m = [0u8; 32];
        m.copy_from_slice(r_m);
        let (ct_m, ss_m) = libcrux_ml_kem::mlkem1024::encapsulate(&pq, m);
        m.zeroize();
        let ss_m = Zeroizing::new(ss_m);

        let ek_f =
            FrodoDynKey::from_bytes(Algorithm::FrodoKem1344Shake, &self.0[MLKEM_EK_LEN..EK_X])
                .map_err(|_| Error::Malformed("FrodoKEM public key"))?;
        let (ct_f, ss_f_dyn) = ek_f
            .encapsulate(mu, salt)
            .map_err(|_| Error::Crypto("FrodoKEM encapsulation"))?;
        let mut ss_f = Zeroizing::new([0u8; 32]);
        ss_f.copy_from_slice(ss_f_dyn.value());
        drop(ss_f_dyn);

        let mut sk_e = Zeroizing::new([0u8; 32]);
        sk_e.copy_from_slice(r_x);
        let mut ct_x = [0u8; 32];
        libcrux_curve25519::secret_to_public(&mut ct_x, &sk_e);
        let mut ek_x = [0u8; 32];
        ek_x.copy_from_slice(&self.0[EK_X..]);
        let mut ss_x = Zeroizing::new([0u8; 32]);
        libcrux_curve25519::ecdh(&mut ss_x, &ek_x, &sk_e)
            .map_err(|_| Error::Crypto("X25519 public key"))?;

        let mut ct = Box::new([0u8; KEM_CIPHERTEXT_LEN]);
        ct[..MLKEM_CT_LEN].copy_from_slice(ct_m.as_slice());
        ct[MLKEM_CT_LEN..CT_X].copy_from_slice(ct_f.value());
        ct[CT_X..].copy_from_slice(&ct_x);
        let ss = combine([&ss_m, &ss_f, &ss_x], &ct, &self.0);
        Ok((KemCiphertext(ct), ss))
    }
}

impl KemCiphertext {
    /// Parses a ciphertext: exactly the three components (anything else is refused); the
    /// contents are not checked (ML-KEM and FrodoKEM reject implicitly).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; KEM_CIPHERTEXT_LEN] = bytes
            .try_into()
            .map_err(|_| Error::Malformed("KEM ciphertext"))?;
        Ok(Self(Box::new(arr)))
    }

    /// The encoding `ct_M || ct_F || ct_X`.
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
    fn component_sizes_match_the_implementations() {
        let sk = KemSecretKey::from_seed(&[1u8; 32]);
        assert_eq!(sk.keys.mlkem.pk().len(), MLKEM_EK_LEN);
        assert_eq!(
            sk.keys.frodo.encapsulation_key().to_bytes().len(),
            FRODO_EK_LEN
        );
        assert_eq!(
            frodo_kem::Ciphertext::<Frodo>::default().len(),
            FRODO_CT_LEN
        );
        assert_eq!(frodo_kem::SharedKey::<Frodo>::default().len(), 32);
        assert_eq!(
            frodo_kem::Key::<FrodoSecret>::default().len(),
            FRODO_SEED_LEN
        );
        let p = Algorithm::FrodoKem1344Shake.params();
        assert_eq!(
            (p.message_length, p.salt_length),
            (FRODO_MU_LEN, FRODO_SALT_LEN)
        );
    }

    #[test]
    fn encapsulate_decapsulate() {
        let sk = KemSecretKey::generate().unwrap();
        let pk = sk.public_key();
        let (ct, ss) = pk.encapsulate().unwrap();
        assert_eq!(*sk.decapsulate(&ct).unwrap(), *ss);
        // Another key gets another secret (implicit rejection).
        let other = KemSecretKey::generate().unwrap();
        assert_ne!(*other.decapsulate(&ct).unwrap(), *ss);
        // Same seed, same key.
        assert!(KemSecretKey::from_seed(sk.seed()).public_key() == pk);
    }

    #[test]
    fn every_encapsulation_is_fresh_and_secrets_follow_their_key() {
        let a = KemSecretKey::from_seed(&[8u8; 32]);
        let b = KemSecretKey::from_seed(&[9u8; 32]);
        let (ct1, ss1) = a.public_key().encapsulate().unwrap();
        let (ct2, ss2) = a.public_key().encapsulate().unwrap();
        assert!(ct1 != ct2);
        assert_ne!(*ss1, *ss2);
        // A ciphertext for one key read with another key gives a third, unrelated secret, and
        // never an error that tells which component refused it.
        let wrong = b.decapsulate(&ct1).unwrap();
        assert_ne!(*wrong, *ss1);
        assert_ne!(*wrong, *ss2);
        assert_eq!(*a.decapsulate(&ct2).unwrap(), *ss2);
    }

    #[test]
    fn every_part_feeds_the_combiner() {
        let sk = KemSecretKey::from_seed(&[7u8; 32]);
        let pk = sk.public_key();
        let (ct, ss) = pk
            .encapsulate_derand(&[3u8; KEM_ENCAPS_RANDOMNESS_LEN])
            .unwrap();
        // Flipping a byte of any component's ciphertext (first and last byte of each, the
        // FrodoKEM salt included) changes the secret.
        for i in [
            0,
            MLKEM_CT_LEN - 1,
            MLKEM_CT_LEN,
            CT_X - 1,
            CT_X - FRODO_SALT_LEN,
            CT_X,
            KEM_CIPHERTEXT_LEN - 1,
        ] {
            let mut bad = ct.as_bytes().to_vec();
            bad[i] ^= 1;
            let bad = KemCiphertext::from_bytes(&bad).unwrap();
            if let Ok(s) = sk.decapsulate(&bad) {
                assert_ne!(*s, *ss, "byte {i}");
            }
        }
    }

    #[test]
    fn a_missing_or_truncated_component_is_refused() {
        let sk = KemSecretKey::from_seed(&[5u8; 32]);
        let pk = sk.public_key();
        let (ct, _) = pk.encapsulate().unwrap();
        let pk = pk.as_bytes();
        let ct = ct.as_bytes();
        // The two-component encodings (without FrodoKEM) and every truncation or extension.
        let mut without_frodo = pk[..MLKEM_EK_LEN].to_vec();
        without_frodo.extend_from_slice(&pk[EK_X..]);
        assert!(KemPublicKey::from_bytes(&without_frodo).is_err());
        let mut without_frodo = ct[..MLKEM_CT_LEN].to_vec();
        without_frodo.extend_from_slice(&ct[CT_X..]);
        assert!(KemCiphertext::from_bytes(&without_frodo).is_err());
        for cut in [1, X25519_LEN, FRODO_SALT_LEN] {
            assert!(KemPublicKey::from_bytes(&pk[..KEM_PUBLIC_LEN - cut]).is_err());
            assert!(KemCiphertext::from_bytes(&ct[..KEM_CIPHERTEXT_LEN - cut]).is_err());
        }
        assert!(KemPublicKey::from_bytes(&pk[X25519_LEN..]).is_err());
        assert!(KemPublicKey::from_bytes(&[pk.as_slice(), &[0]].concat()).is_err());
        assert!(KemCiphertext::from_bytes(&[ct.as_slice(), &[0]].concat()).is_err());
    }

    #[test]
    fn low_order_x25519_share_is_refused() {
        let sk = KemSecretKey::generate().unwrap();
        let (ct, _) = sk.public_key().encapsulate().unwrap();
        let mut bad = ct.as_bytes().to_vec();
        bad[CT_X..].fill(0);
        assert!(sk
            .decapsulate(&KemCiphertext::from_bytes(&bad).unwrap())
            .is_err());
        let mut pk = sk.public_key().as_bytes().to_vec();
        pk[EK_X..].fill(0);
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
