// SPDX-License-Identifier: GPL-3.0-or-later
//! The key derivation of KDBX 4.x: Argon2d and Argon2id (the `argon2` crate) and AES-KDF
//! (AES-256 through aws-lc-rs). The parameters come from the untrusted file, so they are
//! capped: a hostile file cannot make Patina allocate more than [`MAX_ARGON2_MEMORY`] or run
//! for more than about a minute. The memory for Argon2 is reserved fallibly (no abort when it
//! is not there) and wiped after use.

use std::sync::{Condvar, Mutex, PoisonError};

use aws_lc_rs::cipher::{EncryptingKey, UnboundCipherKey, AES_256};
use aws_lc_rs::digest;
use zeroize::{Zeroize, Zeroizing};

use super::super::ProviderError;
use super::header::Dictionary;

pub const AES_KDF_KDBX3: [u8; 16] = [
    0xc9, 0xd9, 0xf3, 0x9a, 0x62, 0x8a, 0x44, 0x60, 0xbf, 0x74, 0x0d, 0x08, 0xc1, 0x8a, 0x4f, 0xea,
];
pub const AES_KDF_KDBX4: [u8; 16] = [
    0x7c, 0x02, 0xbb, 0x82, 0x79, 0xa7, 0x4a, 0xc0, 0x92, 0x7d, 0x11, 0x4a, 0x00, 0x64, 0x82, 0x38,
];
pub const ARGON2D: [u8; 16] = [
    0xef, 0x63, 0x6d, 0xdf, 0x8c, 0x29, 0x44, 0x4b, 0x91, 0xf7, 0xa9, 0xa4, 0x03, 0xe3, 0x0a, 0x0c,
];
pub const ARGON2ID: [u8; 16] = [
    0x9e, 0x29, 0x8b, 0x19, 0x56, 0xdb, 0x47, 0x73, 0xb2, 0x3d, 0xfc, 0x3e, 0xc6, 0xf0, 0xa1, 0xe6,
];

/// Most memory Argon2 may use (1 GiB, in bytes as KeePass stores it).
pub const MAX_ARGON2_MEMORY: u64 = 1 << 30;
/// Most passes of Argon2.
pub const MAX_ARGON2_ITERATIONS: u64 = 10_000;
/// Most work of Argon2: memory in KiB times passes (64 GiB passed over; about a minute on one
/// core of a current laptop at worst).
pub const MAX_ARGON2_WORK: u64 = 64 << 20;
/// Most lanes of Argon2 (the work does not grow with them; KeePassXC uses the core count).
pub const MAX_ARGON2_LANES: u32 = 256;
/// Most rounds of AES-KDF (about as long as the Argon2 cap at worst).
pub const MAX_AES_ROUNDS: u64 = 300_000_000;

/// Argon2 memory of all derivations at once, KiB: as much as one of the largest allowed. Files
/// that unlock together (every file that unlocks with the vault), or reads of a file whose
/// parameters change with every save, wait for each other instead of adding up to many GiB
/// (which wakes the OOM killer, and it takes every terminal of Patina with it).
const MAX_MEMORY_AT_ONCE_KIB: u64 = MAX_ARGON2_MEMORY / 1024;

static IN_FLIGHT: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

/// Whether a derivation of `kib` may start while `used` KiB are in use (one always may).
fn fits(used: u64, kib: u64) -> bool {
    used == 0 || used.saturating_add(kib) <= MAX_MEMORY_AT_ONCE_KIB
}

/// Memory of a running derivation, counted in [`IN_FLIGHT`] until dropped.
struct Reserved(u64);

impl Reserved {
    fn take(kib: u64) -> Reserved {
        let (used, freed) = &IN_FLIGHT;
        let mut used = used.lock().unwrap_or_else(PoisonError::into_inner);
        while !fits(*used, kib) {
            used = freed.wait(used).unwrap_or_else(PoisonError::into_inner);
        }
        *used += kib;
        Reserved(kib)
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        let (used, freed) = &IN_FLIGHT;
        let mut used = used.lock().unwrap_or_else(PoisonError::into_inner);
        *used = used.saturating_sub(self.0);
        freed.notify_all();
    }
}

/// The KDF named by a file's parameters, checked against the caps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kdf {
    Aes {
        rounds: u64,
        seed: [u8; 32],
    },
    Argon2 {
        id: bool,
        salt: Vec<u8>,
        memory_kib: u32,
        iterations: u32,
        lanes: u32,
        version: argon2::Version,
    },
}

impl Kdf {
    /// Reads and checks the KDF parameters of a header.
    pub fn from_params(params: &Dictionary) -> Result<Kdf, ProviderError> {
        const WHAT: &str = "key derivation parameters";
        let uuid = params.bytes("$UUID").ok_or(ProviderError::Corrupt(WHAT))?;
        if uuid == AES_KDF_KDBX3 || uuid == AES_KDF_KDBX4 {
            let rounds = params.u64("R").ok_or(ProviderError::Corrupt(WHAT))?;
            let seed: [u8; 32] = params
                .bytes("S")
                .and_then(|s| s.try_into().ok())
                .ok_or(ProviderError::Corrupt(WHAT))?;
            if rounds > MAX_AES_ROUNDS {
                return Err(ProviderError::TooLarge("key derivation rounds"));
            }
            return Ok(Kdf::Aes { rounds, seed });
        }
        let id = if uuid == ARGON2ID {
            true
        } else if uuid == ARGON2D {
            false
        } else {
            return Err(ProviderError::Unsupported("this key derivation function"));
        };
        let salt = params.bytes("S").ok_or(ProviderError::Corrupt(WHAT))?;
        if !(8..=64).contains(&salt.len()) {
            return Err(ProviderError::Corrupt(WHAT));
        }
        let memory = params.u64("M").ok_or(ProviderError::Corrupt(WHAT))?;
        let iterations = params.u64("I").ok_or(ProviderError::Corrupt(WHAT))?;
        let lanes = params.u32("P").ok_or(ProviderError::Corrupt(WHAT))?;
        let version = match params.u32("V").ok_or(ProviderError::Corrupt(WHAT))? {
            0x10 => argon2::Version::V0x10,
            0x13 => argon2::Version::V0x13,
            _ => return Err(ProviderError::Unsupported("this Argon2 version")),
        };
        // A secret key or associated data: KeePassXC never writes them (and ignores them).
        if params.bytes("K").is_some_and(|k| !k.is_empty())
            || params.bytes("A").is_some_and(|a| !a.is_empty())
        {
            return Err(ProviderError::Unsupported(
                "Argon2 with a secret key or associated data",
            ));
        }
        if memory > MAX_ARGON2_MEMORY {
            return Err(ProviderError::TooLarge("key derivation memory"));
        }
        if iterations > MAX_ARGON2_ITERATIONS {
            return Err(ProviderError::TooLarge("key derivation rounds"));
        }
        if lanes == 0 || lanes > MAX_ARGON2_LANES || iterations == 0 {
            return Err(ProviderError::Corrupt(WHAT));
        }
        // KeePass stores bytes; Argon2 counts KiB (as KeePassXC: rounded down).
        let memory_kib = memory / 1024;
        if memory_kib < 8 * u64::from(lanes) {
            return Err(ProviderError::Corrupt(WHAT));
        }
        if memory_kib.saturating_mul(iterations) > MAX_ARGON2_WORK {
            return Err(ProviderError::TooLarge("key derivation work"));
        }
        Ok(Kdf::Argon2 {
            id,
            salt: salt.to_vec(),
            // Both below their caps, which fit into u32.
            memory_kib: u32::try_from(memory_kib).map_err(|_| ProviderError::Corrupt(WHAT))?,
            iterations: u32::try_from(iterations).map_err(|_| ProviderError::Corrupt(WHAT))?,
            lanes,
            version,
        })
    }

    /// The transformed key from the composite key.
    pub fn derive(&self, composite: &[u8; 32]) -> Result<Zeroizing<[u8; 32]>, ProviderError> {
        match self {
            Kdf::Aes { rounds, seed } => aes_kdf(composite, seed, *rounds),
            Kdf::Argon2 {
                id,
                salt,
                memory_kib,
                iterations,
                lanes,
                version,
            } => argon2(
                composite,
                salt,
                *id,
                *memory_kib,
                *iterations,
                *lanes,
                *version,
            ),
        }
    }
}

/// AES-KDF: both halves of the key encrypted `rounds` times with AES-256-ECB under `seed`,
/// then SHA-256.
fn aes_kdf(
    composite: &[u8; 32],
    seed: &[u8; 32],
    rounds: u64,
) -> Result<Zeroizing<[u8; 32]>, ProviderError> {
    let failed = |_| ProviderError::Failed("AES-KDF".to_owned());
    let key = UnboundCipherKey::new(&AES_256, seed).map_err(failed)?;
    let key = EncryptingKey::ecb(key).map_err(failed)?;
    let mut block = Zeroizing::new(*composite);
    for _ in 0..rounds {
        // ECB: the two 16-byte halves independently, in one call.
        key.encrypt(block.as_mut_slice()).map_err(failed)?;
    }
    let hash = digest::digest(&digest::SHA256, block.as_slice());
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(hash.as_ref());
    Ok(out)
}

#[allow(
    clippy::too_many_arguments,
    reason = "the Argon2 parameters, each checked by the caller"
)]
fn argon2(
    composite: &[u8; 32],
    salt: &[u8],
    id: bool,
    memory_kib: u32,
    iterations: u32,
    lanes: u32,
    version: argon2::Version,
) -> Result<Zeroizing<[u8; 32]>, ProviderError> {
    let invalid = |_| ProviderError::Corrupt("key derivation parameters");
    let params = argon2::Params::new(memory_kib, iterations, lanes, Some(32)).map_err(invalid)?;
    let blocks = params.block_count();
    let algorithm = if id {
        argon2::Algorithm::Argon2id
    } else {
        argon2::Algorithm::Argon2d
    };
    let argon = argon2::Argon2::new(algorithm, version, params);
    let _reserved = Reserved::take(u64::from(memory_kib));
    // Reserved fallibly: a machine without the memory gets an error, not an abort.
    let mut memory: Vec<argon2::Block> = Vec::new();
    memory
        .try_reserve_exact(blocks)
        .map_err(|_| ProviderError::TooLarge("key derivation memory"))?;
    memory.resize(blocks, argon2::Block::default());
    let mut out = Zeroizing::new([0u8; 32]);
    let result = argon.hash_password_into_with_memory(
        composite,
        salt,
        out.as_mut_slice(),
        memory.as_mut_slice(),
    );
    memory.iter_mut().for_each(Zeroize::zeroize);
    result.map_err(invalid)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::header::dictionary;
    use super::super::header::tests::{dict, entry};
    use super::*;

    fn argon_params(uuid: &[u8], memory: u64, iterations: u64, lanes: u32) -> Dictionary {
        dictionary(&dict(&[
            entry(0x42, "$UUID", uuid),
            entry(0x42, "S", &[5; 32]),
            entry(0x05, "M", &memory.to_le_bytes()),
            entry(0x05, "I", &iterations.to_le_bytes()),
            entry(0x04, "P", &lanes.to_le_bytes()),
            entry(0x04, "V", &0x13u32.to_le_bytes()),
        ]))
        .unwrap()
    }

    #[test]
    fn derivations_at_once_never_hold_more_memory_than_the_largest_one_allowed() {
        use std::time::Duration;
        let max = MAX_MEMORY_AT_ONCE_KIB;
        assert!(fits(0, max) && fits(max / 2, max / 2));
        assert!(!fits(max / 2, max / 2 + 1) && !fits(1, max));
        let first = Reserved::take(max);
        let (tx, rx) = std::sync::mpsc::channel();
        let second = std::thread::spawn(move || {
            let _reserved = Reserved::take(64);
            tx.send(()).unwrap();
        });
        // It cannot start while the first holds everything (this wait only limits the look).
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        drop(first);
        rx.recv_timeout(Duration::from_secs(60))
            .expect("it starts once the first is done");
        second.join().unwrap();
    }

    /// The KeePass mapping (composite key as password, the file's salt, 32 bytes out) gives
    /// what the crate gives for the same inputs, and the two variants differ. The real files
    /// in `testdata/kdbx/` check the whole path against KeePassXC.
    #[test]
    fn argon2_matches_known_answers() {
        let composite = [1u8; 32];
        let salt = [2u8; 16];
        let d = argon2(&composite, &salt, false, 32, 3, 4, argon2::Version::V0x13).unwrap();
        let id = argon2(&composite, &salt, true, 32, 3, 4, argon2::Version::V0x13).unwrap();
        assert_ne!(*d, *id, "the two variants differ");
        // The same through the crate's plain interface: the KeePass mapping adds nothing.
        for (variant, out) in [
            (argon2::Algorithm::Argon2d, &d),
            (argon2::Algorithm::Argon2id, &id),
        ] {
            let mut expected = [0u8; 32];
            argon2::Argon2::new(
                variant,
                argon2::Version::V0x13,
                argon2::Params::new(32, 3, 4, Some(32)).unwrap(),
            )
            .hash_password_into(&composite, &salt, &mut expected)
            .unwrap();
            assert_eq!(**out, expected);
        }
    }

    /// AES-KDF with zero rounds is SHA-256 of the key; one round is one AES-256 encryption
    /// of each half (FIPS-197 C.3: key 00..1f, plaintext 00112233…ff → 8ea2b7ca…).
    #[test]
    fn aes_kdf_matches_known_answers() {
        let seed: [u8; 32] = std::array::from_fn(|i| i as u8);
        let mut composite = [0u8; 32];
        for (i, b) in composite.iter_mut().enumerate() {
            *b = ((i % 16) as u8) * 0x11;
        }
        let zero = aes_kdf(&composite, &seed, 0).unwrap();
        assert_eq!(
            zero.as_slice(),
            digest::digest(&digest::SHA256, &composite).as_ref()
        );
        let one = aes_kdf(&composite, &seed, 1).unwrap();
        let block: [u8; 16] = [
            0x8e, 0xa2, 0xb7, 0xca, 0x51, 0x67, 0x45, 0xbf, 0xea, 0xfc, 0x49, 0x90, 0x4b, 0x49,
            0x60, 0x89,
        ];
        let both = [block, block].concat();
        assert_eq!(
            one.as_slice(),
            digest::digest(&digest::SHA256, &both).as_ref()
        );
    }

    #[test]
    fn hostile_kdf_parameters_are_capped_before_any_work() {
        // Within the caps.
        assert!(Kdf::from_params(&argon_params(&ARGON2D, 64 << 20, 10, 4)).is_ok());
        assert!(Kdf::from_params(&argon_params(&ARGON2ID, 1 << 30, 64, 8)).is_ok());
        // Gigabytes, hours, zero or absurd lanes, too little memory for the lanes.
        for (memory, iterations, lanes, error) in [
            (
                u64::MAX,
                1,
                1,
                ProviderError::TooLarge("key derivation memory"),
            ),
            (
                (1 << 30) + 1024,
                1,
                1,
                ProviderError::TooLarge("key derivation memory"),
            ),
            (
                1 << 20,
                u64::MAX,
                1,
                ProviderError::TooLarge("key derivation rounds"),
            ),
            (
                1 << 30,
                65,
                1,
                ProviderError::TooLarge("key derivation work"),
            ),
            (
                1 << 20,
                0,
                1,
                ProviderError::Corrupt("key derivation parameters"),
            ),
            (
                1 << 20,
                1,
                0,
                ProviderError::Corrupt("key derivation parameters"),
            ),
            (
                1 << 20,
                1,
                u32::MAX,
                ProviderError::Corrupt("key derivation parameters"),
            ),
            (
                8 * 1024,
                1,
                4,
                ProviderError::Corrupt("key derivation parameters"),
            ),
        ] {
            assert_eq!(
                Kdf::from_params(&argon_params(&ARGON2D, memory, iterations, lanes)),
                Err(error),
                "{memory} {iterations} {lanes}"
            );
        }
        let aes = |rounds: u64| {
            dictionary(&dict(&[
                entry(0x42, "$UUID", &AES_KDF_KDBX4),
                entry(0x05, "R", &rounds.to_le_bytes()),
                entry(0x42, "S", &[3; 32]),
            ]))
            .unwrap()
        };
        assert!(Kdf::from_params(&aes(MAX_AES_ROUNDS)).is_ok());
        assert_eq!(
            Kdf::from_params(&aes(u64::MAX)),
            Err(ProviderError::TooLarge("key derivation rounds"))
        );
        // Unknown KDF, missing or wrong-typed parameters, a secret key, an unknown version.
        let unknown = dictionary(&dict(&[entry(0x42, "$UUID", &[9; 16])])).unwrap();
        assert!(matches!(
            Kdf::from_params(&unknown),
            Err(ProviderError::Unsupported(_))
        ));
        let typed_wrong = dictionary(&dict(&[
            entry(0x42, "$UUID", &AES_KDF_KDBX4),
            entry(0x04, "R", &5u32.to_le_bytes()),
            entry(0x42, "S", &[3; 32]),
        ]))
        .unwrap();
        assert!(Kdf::from_params(&typed_wrong).is_err());
        let with_secret = dictionary(&dict(&[
            entry(0x42, "$UUID", &ARGON2ID),
            entry(0x42, "S", &[5; 32]),
            entry(0x05, "M", &(1u64 << 20).to_le_bytes()),
            entry(0x05, "I", &2u64.to_le_bytes()),
            entry(0x04, "P", &1u32.to_le_bytes()),
            entry(0x04, "V", &0x13u32.to_le_bytes()),
            entry(0x42, "K", b"secret"),
        ]))
        .unwrap();
        assert!(matches!(
            Kdf::from_params(&with_secret),
            Err(ProviderError::Unsupported(_))
        ));
        let short_salt = dictionary(&dict(&[
            entry(0x42, "$UUID", &ARGON2ID),
            entry(0x42, "S", &[5; 4]),
            entry(0x05, "M", &(1u64 << 20).to_le_bytes()),
            entry(0x05, "I", &2u64.to_le_bytes()),
            entry(0x04, "P", &1u32.to_le_bytes()),
            entry(0x04, "V", &0x13u32.to_le_bytes()),
        ]))
        .unwrap();
        assert!(Kdf::from_params(&short_salt).is_err());
    }
}
