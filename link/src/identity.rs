//! Device identities and their certificate chain.
//!
//! ```text
//! root key (SLH-DSA-SHA2-256s)              long-lived; its hash is the fingerprint
//!   └─ signs DeviceCertificate              device key (Ed25519 + ML-DSA-87), epoch
//!        └─ device key signs KemCertificate static hybrid KEM key, epoch
//! ```
//!
//! Peers pin only the root key (at pairing). A device can rotate its device key (one slow
//! root signature) or its static KEM key (one fast device-key signature) at any time; peers
//! accept the new chain when it verifies up to the pinned root and its epochs are newer, and
//! refuse older ones (no rollback to a replaced, possibly leaked key).

use std::fmt;

use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::kem::{KemPublicKey, KemSecretKey, KEM_PUBLIC_LEN, KEM_SEED_LEN};
use crate::primitives::{ct_eq, sha3_256};
use crate::sign::{
    RootSignature, RootSigningKey, RootVerifyingKey, Signature, SigningKey, VerifyingKey,
    HYBRID_PUBLIC_LEN, HYBRID_SEED_LEN, HYBRID_SIG_LEN, ROOT_PUBLIC_LEN, ROOT_SEED_LEN,
    ROOT_SIG_LEN,
};
use crate::wire::{Reader, Writer};

const CTX_DEVICE_CERT: &[u8] = b"patina-link device certificate v1";
const CTX_KEM_CERT: &[u8] = b"patina-link kem certificate v1";
const FINGERPRINT_LABEL: &[u8] = b"patina-link fingerprint v1";
const IDENTITY_VERSION: u8 = 1;
const SECRET_VERSION: u8 = 1;

/// Encoded length of a [`PublicIdentity`].
pub const PUBLIC_IDENTITY_LEN: usize = 1
    + ROOT_PUBLIC_LEN
    + (4 + 8 + HYBRID_PUBLIC_LEN + ROOT_SIG_LEN)
    + (4 + 8 + KEM_PUBLIC_LEN + HYBRID_SIG_LEN);

/// The fingerprint of a device: SHA3-256 over a label and the public root key. It stays the
/// same across rotations of the device and KEM keys.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fingerprint(pub [u8; 32]);

impl Fingerprint {
    /// The fingerprint of a root key.
    pub fn of(root: &RootVerifyingKey) -> Self {
        let mut input = Vec::with_capacity(FINGERPRINT_LABEL.len() + ROOT_PUBLIC_LEN);
        input.extend_from_slice(FINGERPRINT_LABEL);
        input.extend_from_slice(root.as_bytes());
        Self(sha3_256(&input))
    }

    /// The first 128 bits as 8 groups of 4 hex digits, for lists.
    pub fn short(&self) -> String {
        groups(&self.0[..16])
    }

    /// Parses the full form ([`fmt::Display`]); spaces and case do not matter.
    pub fn parse(s: &str) -> Option<Self> {
        let hex: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        // Only hex digits: `from_str_radix` would also take a sign (`+A`).
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
        }
        Some(Self(out))
    }

    /// Constant-time comparison.
    pub fn ct_eq(&self, other: &Fingerprint) -> bool {
        ct_eq(&self.0, &other.0)
    }
}

fn groups(bytes: &[u8]) -> String {
    bytes
        .chunks(2)
        .map(|c| c.iter().map(|b| format!("{b:02X}")).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The full fingerprint: 16 groups of 4 hex digits.
impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&groups(&self.0))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Fingerprint({})", self.short())
    }
}

/// The root key's signature over a device key.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DeviceCertificate {
    /// Rotation counter of the device key, starting at 1.
    pub epoch: u32,
    /// Creation time, seconds since the Unix epoch (informational).
    pub created: u64,
    /// The hybrid device key.
    pub signing_key: VerifyingKey,
    /// SLH-DSA signature by the root key.
    pub root_signature: RootSignature,
}

/// The device key's signature over the static KEM key used by the handshake.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct KemCertificate {
    /// Rotation counter of the KEM key, starting at 1.
    pub epoch: u32,
    /// Creation time, seconds since the Unix epoch (informational).
    pub created: u64,
    /// The static hybrid KEM key.
    pub kem_key: KemPublicKey,
    /// Hybrid signature by the device key.
    pub signature: Signature,
}

fn device_cert_message(
    root: &RootVerifyingKey,
    epoch: u32,
    created: u64,
    key: &VerifyingKey,
) -> Vec<u8> {
    let mut w = Writer::with_capacity(ROOT_PUBLIC_LEN + 12 + HYBRID_PUBLIC_LEN);
    w.raw(root.as_bytes())
        .u32(epoch)
        .u64(created)
        .raw(key.as_bytes());
    w.finish()
}

fn kem_cert_message(
    root: &RootVerifyingKey,
    device_epoch: u32,
    epoch: u32,
    created: u64,
    key: &KemPublicKey,
) -> Vec<u8> {
    let mut w = Writer::with_capacity(ROOT_PUBLIC_LEN + 16 + KEM_PUBLIC_LEN);
    w.raw(root.as_bytes())
        .u32(device_epoch)
        .u32(epoch)
        .u64(created)
        .raw(key.as_bytes());
    w.finish()
}

/// Everything a peer needs to know about a device: its root key and the current chain. It is
/// pinned at pairing and sent (encrypted) in every handshake, so rotations spread by themselves.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PublicIdentity {
    /// The public root key.
    pub root: RootVerifyingKey,
    /// The current device certificate.
    pub device: DeviceCertificate,
    /// The current KEM certificate.
    pub kem: KemCertificate,
}

impl PublicIdentity {
    /// The fingerprint (of the root key).
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of(&self.root)
    }

    /// Verifies the whole chain: root → device key → KEM key.
    pub fn verify(&self) -> Result<()> {
        let d = &self.device;
        self.root.verify(
            CTX_DEVICE_CERT,
            &device_cert_message(&self.root, d.epoch, d.created, &d.signing_key),
            &d.root_signature,
        )?;
        let k = &self.kem;
        d.signing_key.verify(
            CTX_KEM_CERT,
            &kem_cert_message(&self.root, d.epoch, k.epoch, k.created, &k.kem_key),
            &k.signature,
        )
    }

    /// Whether `newer` may replace this pinned identity: same root, a chain that verifies, and
    /// epochs that are not older (equal epochs must be the same certificates). Returns `true`
    /// when something changed.
    pub fn check_update(&self, newer: &PublicIdentity) -> Result<bool> {
        if self.root != newer.root {
            return Err(Error::UnknownPeer);
        }
        if newer == self {
            return Ok(false);
        }
        let old = (self.device.epoch, self.kem.epoch);
        let new = (newer.device.epoch, newer.kem.epoch);
        if new < old
            || (newer.device.epoch == self.device.epoch && newer.device != self.device)
            || (new == old && newer.kem != self.kem)
        {
            return Err(Error::Replay);
        }
        newer.verify()?;
        Ok(true)
    }

    /// The encoding (fixed length, [`PUBLIC_IDENTITY_LEN`]).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::with_capacity(PUBLIC_IDENTITY_LEN);
        w.u8(IDENTITY_VERSION).raw(self.root.as_bytes());
        w.u32(self.device.epoch)
            .u64(self.device.created)
            .raw(self.device.signing_key.as_bytes())
            .raw(self.device.root_signature.as_bytes());
        w.u32(self.kem.epoch)
            .u64(self.kem.created)
            .raw(self.kem.kem_key.as_bytes())
            .raw(self.kem.signature.as_bytes());
        w.finish()
    }

    /// Parses an identity. Does **not** verify the signatures: call [`PublicIdentity::verify`]
    /// (or [`PublicIdentity::check_update`]).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes);
        let v = r.u8("identity version")?;
        if v != IDENTITY_VERSION {
            return Err(Error::UnsupportedVersion(v));
        }
        let id = Self::read(&mut r)?;
        r.finish("identity")?;
        Ok(id)
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self> {
        let root = RootVerifyingKey::from_bytes(r.raw(ROOT_PUBLIC_LEN, "root key")?)?;
        let device = DeviceCertificate {
            epoch: r.u32("device epoch")?,
            created: r.u64("device created")?,
            signing_key: VerifyingKey::from_bytes(r.raw(HYBRID_PUBLIC_LEN, "device key")?)?,
            root_signature: RootSignature::from_bytes(r.raw(ROOT_SIG_LEN, "root signature")?)?,
        };
        let kem = KemCertificate {
            epoch: r.u32("kem epoch")?,
            created: r.u64("kem created")?,
            kem_key: KemPublicKey::from_bytes(r.raw(KEM_PUBLIC_LEN, "kem key")?)?,
            signature: Signature::from_bytes(r.raw(HYBRID_SIG_LEN, "kem signature")?)?,
        };
        Ok(Self { root, device, kem })
    }
}

/// The secret side of this device: root key, device key and static KEM key (plus the
/// previous KEM key for a grace period after a rotation, so handshakes that peers started
/// with the old key still work). Store [`DeviceIdentity::secret_bytes`] in the keyring and the
/// public identity anywhere.
pub struct DeviceIdentity {
    root: RootSigningKey,
    device_key: SigningKey,
    kem_key: KemSecretKey,
    previous_kem: Option<KemSecretKey>,
    public: PublicIdentity,
}

impl fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceIdentity({:?})", self.public.fingerprint())
    }
}

impl DeviceIdentity {
    /// A new identity: three fresh keys and two certificates. Slow (one SLH-DSA signature,
    /// about a second): run it off the UI thread.
    pub fn generate(now_unix: u64) -> Result<Self> {
        let root = RootSigningKey::generate()?;
        let device_key = SigningKey::generate()?;
        let kem_key = KemSecretKey::generate()?;
        let root_pub = root.verifying_key();
        let device = sign_device(&root, &root_pub, &device_key, 1, now_unix)?;
        let kem = sign_kem(&device_key, &root_pub, 1, &kem_key, 1, now_unix)?;
        Ok(Self {
            root,
            device_key,
            kem_key,
            previous_kem: None,
            public: PublicIdentity {
                root: root_pub,
                device,
                kem,
            },
        })
    }

    /// The public identity to hand to peers.
    pub fn public(&self) -> &PublicIdentity {
        &self.public
    }

    /// This device's fingerprint.
    pub fn fingerprint(&self) -> Fingerprint {
        self.public.fingerprint()
    }

    /// Signs with the device key (hybrid). `context` separates the uses (at most 255 bytes).
    pub fn sign(&self, context: &[u8], message: &[u8]) -> Result<Signature> {
        self.device_key.sign(context, message)
    }

    /// The static KEM keys a handshake may have been started with: the current one first.
    pub(crate) fn kem_keys(&self) -> impl Iterator<Item = &KemSecretKey> {
        std::iter::once(&self.kem_key).chain(self.previous_kem.as_ref())
    }

    pub(crate) fn kem_secret(&self) -> &KemSecretKey {
        &self.kem_key
    }

    /// Replaces the device key; the root signs the new one (slow, about a second) and the new
    /// key signs the current KEM key again.
    pub fn rotate_device_key(&mut self, now_unix: u64) -> Result<()> {
        let device_key = SigningKey::generate()?;
        let epoch = self
            .public
            .device
            .epoch
            .checked_add(1)
            .ok_or(Error::State)?;
        let device = sign_device(&self.root, &self.public.root, &device_key, epoch, now_unix)?;
        let kem_epoch = self.public.kem.epoch.checked_add(1).ok_or(Error::State)?;
        let kem = sign_kem(
            &device_key,
            &self.public.root,
            epoch,
            &self.kem_key,
            kem_epoch,
            now_unix,
        )?;
        self.device_key = device_key;
        self.public.device = device;
        self.public.kem = kem;
        Ok(())
    }

    /// Replaces the static KEM key (fast); the old one stays usable for answering handshakes
    /// until the next rotation or [`DeviceIdentity::forget_previous_kem_key`].
    pub fn rotate_kem_key(&mut self, now_unix: u64) -> Result<()> {
        let kem_key = KemSecretKey::generate()?;
        let epoch = self.public.kem.epoch.checked_add(1).ok_or(Error::State)?;
        let kem = sign_kem(
            &self.device_key,
            &self.public.root,
            self.public.device.epoch,
            &kem_key,
            epoch,
            now_unix,
        )?;
        self.previous_kem = Some(std::mem::replace(&mut self.kem_key, kem_key));
        self.public.kem = kem;
        Ok(())
    }

    /// Ends the grace period of the previous KEM key.
    pub fn forget_previous_kem_key(&mut self) {
        self.previous_kem = None;
    }

    /// Whether the previous KEM key is still kept.
    pub fn has_previous_kem_key(&self) -> bool {
        self.previous_kem.is_some()
    }

    /// The secret seeds (root, device key, KEM key, previous KEM key) for the keyring.
    pub fn secret_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(
            2 + ROOT_SEED_LEN + HYBRID_SEED_LEN + 2 * KEM_SEED_LEN,
        ));
        out.push(SECRET_VERSION);
        out.extend_from_slice(self.root.seed());
        out.extend_from_slice(self.device_key.seed());
        out.extend_from_slice(self.kem_key.seed());
        match &self.previous_kem {
            Some(k) => {
                out.push(1);
                out.extend_from_slice(k.seed());
            }
            None => out.push(0),
        }
        out
    }

    /// Restores an identity from [`DeviceIdentity::secret_bytes`] and its stored public
    /// identity; fails unless the two belong together and the chain verifies. Secrets of a KEM
    /// rotation whose public identity was never stored (the secrets are written first) give
    /// the identity before that rotation: its KEM key is their previous one.
    pub fn from_parts(secret: &[u8], public: PublicIdentity) -> Result<Self> {
        let mut r = Reader::new(secret);
        let v = r.u8("secret version")?;
        if v != SECRET_VERSION {
            return Err(Error::UnsupportedVersion(v));
        }
        let root =
            RootSigningKey::from_seed(&Zeroizing::new(r.array::<ROOT_SEED_LEN>("root seed")?));
        let device_key =
            SigningKey::from_seed(&Zeroizing::new(r.array::<HYBRID_SEED_LEN>("device seed")?));
        let mut kem_key =
            KemSecretKey::from_seed(&Zeroizing::new(r.array::<KEM_SEED_LEN>("kem seed")?));
        let mut previous_kem = match r.u8("previous kem")? {
            0 => None,
            1 => Some(KemSecretKey::from_seed(&Zeroizing::new(
                r.array::<KEM_SEED_LEN>("kem seed")?,
            ))),
            _ => return Err(Error::Malformed("previous kem")),
        };
        r.finish("secret")?;
        let unfinished = kem_key.public_key() != public.kem.kem_key
            && previous_kem
                .as_ref()
                .is_some_and(|previous| previous.public_key() == public.kem.kem_key);
        if unfinished {
            kem_key = previous_kem.take().ok_or(Error::State)?;
        }
        if root.verifying_key() != public.root
            || device_key.verifying_key() != public.device.signing_key
            || kem_key.public_key() != public.kem.kem_key
        {
            return Err(Error::Malformed("secret and public identity differ"));
        }
        public.verify()?;
        Ok(Self {
            root,
            device_key,
            kem_key,
            previous_kem,
            public,
        })
    }
}

fn sign_device(
    root: &RootSigningKey,
    root_pub: &RootVerifyingKey,
    key: &SigningKey,
    epoch: u32,
    now: u64,
) -> Result<DeviceCertificate> {
    let signing_key = key.verifying_key();
    let root_signature = root.sign(
        CTX_DEVICE_CERT,
        &device_cert_message(root_pub, epoch, now, &signing_key),
    )?;
    Ok(DeviceCertificate {
        epoch,
        created: now,
        signing_key,
        root_signature,
    })
}

fn sign_kem(
    device_key: &SigningKey,
    root_pub: &RootVerifyingKey,
    device_epoch: u32,
    kem: &KemSecretKey,
    epoch: u32,
    now: u64,
) -> Result<KemCertificate> {
    let kem_key = kem.public_key();
    let signature = device_key.sign(
        CTX_KEM_CERT,
        &kem_cert_message(root_pub, device_epoch, epoch, now, &kem_key),
    )?;
    Ok(KemCertificate {
        epoch,
        created: now,
        kem_key,
        signature,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::kem::{FRODO_EK_LEN, X25519_LEN};
    use std::sync::OnceLock;

    /// Two identities shared by the tests of the crate (generating one costs a root signature).
    pub(crate) fn alice() -> &'static DeviceIdentity {
        static A: OnceLock<DeviceIdentity> = OnceLock::new();
        A.get_or_init(|| DeviceIdentity::generate(1_700_000_000).unwrap())
    }

    pub(crate) fn bob() -> &'static DeviceIdentity {
        static B: OnceLock<DeviceIdentity> = OnceLock::new();
        B.get_or_init(|| DeviceIdentity::generate(1_700_000_001).unwrap())
    }

    pub(crate) fn clone_identity(id: &DeviceIdentity) -> DeviceIdentity {
        DeviceIdentity::from_parts(&id.secret_bytes(), id.public().clone()).unwrap()
    }

    #[test]
    fn chain_verifies_and_round_trips() {
        let a = alice();
        a.public().verify().unwrap();
        let bytes = a.public().to_bytes();
        assert_eq!(bytes.len(), PUBLIC_IDENTITY_LEN);
        let back = PublicIdentity::from_bytes(&bytes).unwrap();
        assert_eq!(&back, a.public());
        let restored = clone_identity(a);
        assert_eq!(restored.fingerprint(), a.fingerprint());
        // Secrets of one device with the public identity of another are refused.
        assert!(DeviceIdentity::from_parts(&bob().secret_bytes(), a.public().clone()).is_err());
        assert_eq!(
            Fingerprint::parse(&a.fingerprint().to_string()),
            Some(a.fingerprint())
        );
    }

    /// Only hex digits form a fingerprint: `u8::from_str_radix` alone would take `+A` as 0x0A.
    #[test]
    fn fingerprint_parse_refuses_signs() {
        let fp = alice().fingerprint().to_string().replace(' ', "");
        let signed = format!("+{}", &fp[1..]);
        assert_eq!(Fingerprint::parse(&signed), None);
        assert_eq!(Fingerprint::parse(&"+0".repeat(32)), None);
        assert_eq!(Fingerprint::parse(&fp), Some(alice().fingerprint()));
    }

    #[test]
    fn tampered_certificates_fail() {
        let mut bytes = alice().public().to_bytes();
        // A byte of the device key, then a byte of the KEM key's X25519 and FrodoKEM parts:
        // the device key's signature covers every component.
        for i in [
            1 + ROOT_PUBLIC_LEN + 12 + 5,
            PUBLIC_IDENTITY_LEN - HYBRID_SIG_LEN - 10,
            PUBLIC_IDENTITY_LEN - HYBRID_SIG_LEN - X25519_LEN - FRODO_EK_LEN / 2,
        ] {
            bytes[i] ^= 1;
            if let Ok(id) = PublicIdentity::from_bytes(&bytes) {
                assert!(id.verify().is_err(), "byte {i}");
            }
            bytes[i] ^= 1;
        }
        // An identity whose KEM key lacks the FrodoKEM part does not even parse.
        let kem_end = PUBLIC_IDENTITY_LEN - HYBRID_SIG_LEN - X25519_LEN;
        let mut cut = bytes.clone();
        cut.drain(kem_end - FRODO_EK_LEN..kem_end);
        assert!(PublicIdentity::from_bytes(&cut).is_err());
        // Mixing the chain of two devices fails.
        let mut mixed = alice().public().clone();
        mixed.kem = bob().public().kem.clone();
        assert!(mixed.verify().is_err());
    }

    #[test]
    fn rotation_is_accepted_forward_only() {
        let mut a = clone_identity(alice());
        let old = a.public().clone();
        a.rotate_kem_key(1_700_000_100).unwrap();
        let kem_rotated = a.public().clone();
        assert_eq!(old.check_update(&kem_rotated), Ok(true));
        assert_eq!(kem_rotated.check_update(&old), Err(Error::Replay));
        assert_eq!(a.kem_keys().count(), 2);
        a.rotate_device_key(1_700_000_200).unwrap();
        let device_rotated = a.public().clone();
        assert_eq!(kem_rotated.check_update(&device_rotated), Ok(true));
        assert_eq!(
            device_rotated.check_update(&kem_rotated),
            Err(Error::Replay)
        );
        assert_eq!(device_rotated.fingerprint(), old.fingerprint());
        // Another device's identity is never an update.
        assert_eq!(old.check_update(bob().public()), Err(Error::UnknownPeer));
        // Secrets survive the round trip with the previous KEM key.
        let back = DeviceIdentity::from_parts(&a.secret_bytes(), a.public().clone()).unwrap();
        assert_eq!(back.kem_keys().count(), 2);
    }

    #[test]
    fn secrets_of_an_unstored_kem_rotation_restore_the_identity_before_it() {
        let a = clone_identity(alice());
        let stored = a.public().clone();
        let mut rotated = clone_identity(&a);
        rotated.rotate_kem_key(1_700_000_100).unwrap();
        assert!(rotated.has_previous_kem_key() && !a.has_previous_kem_key());
        // The keyring holds the rotated secrets, the file still the old public identity.
        let back = DeviceIdentity::from_parts(&rotated.secret_bytes(), stored.clone()).unwrap();
        assert_eq!(back.public(), &stored);
        assert_eq!(back.kem_secret().public_key(), stored.kem.kem_key);
        assert!(!back.has_previous_kem_key());
        // Secrets that fit neither key still fail.
        let mut other = clone_identity(&rotated);
        other.rotate_kem_key(1_700_000_200).unwrap();
        assert!(DeviceIdentity::from_parts(&other.secret_bytes(), stored).is_err());
        // Forgetting the previous key ends its grace.
        rotated.forget_previous_kem_key();
        assert_eq!(rotated.kem_keys().count(), 1);
    }
}
