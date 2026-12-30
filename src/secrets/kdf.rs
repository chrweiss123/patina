// SPDX-License-Identifier: GPL-3.0-or-later
//! From the password (and the security key's answer) to the vault key.
//!
//! Argon2id (RFC 9106, version 1.3) turns the password and a 32-byte random salt into 32
//! bytes. With a security key, its FIDO2 `hmac-secret` answer (32 bytes) joins them: the key is
//! HKDF-SHA-512 over both, so each of the two alone gives nothing. Without one, HKDF runs over
//! the Argon2 output alone (one way for both cases).
//!
//! The parameters live in the vault header, so they can be raised later: a vault whose
//! parameters are below today's [`DEFAULT`] is encrypted again with them when it is unlocked.
//! A header below the [`FLOOR`] (no Patina ever wrote one) is refused like a wrong password.
//!
//! Measured on the reference laptop (Intel i7-1365U, release build of argon2 0.5.3, which
//! computes the lanes one after another; one run each, 29 Dec 2026):
//!
//! | memory  | passes | lanes | time    |
//! |---------|--------|-------|---------|
//! | 256 MiB | 3      | 4     | 0.32 s  |
//! | 512 MiB | 3      | 4     | 0.61 s  |
//! | 1 GiB   | 2      | 4     | 0.84 s  |
//!
//! The default is 512 MiB with 3 passes (about 0.6 s there, 1–2 s on slower machines); two
//! passes are not allowed (t ≥ 3), and the floor is 256 MiB with 3 passes.

use std::io;

use argon2::{Algorithm, Argon2, Block, Params, Version};
use aws_lc_rs::hkdf;
use zeroize::Zeroize;

use super::memory::{LockedBytes, Password};

/// Length of the Argon2 salt.
pub const SALT_LEN: usize = 32;
/// Length of the vault key (XChaCha20-Poly1305: 256 bits).
pub const KEY_LEN: usize = 32;

/// Argon2id parameters as stored in the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_kib: u32,
    /// Passes.
    pub t: u32,
    /// Lanes.
    pub p: u32,
}

/// No vault is written or read below this: 256 MiB, 3 passes (lanes: at least 1).
pub const FLOOR: KdfParams = KdfParams {
    m_kib: 256 * 1024,
    t: 3,
    p: 1,
};

/// New vaults, and vaults below it after their next unlock: 512 MiB, 3 passes, 4 lanes.
pub const DEFAULT: KdfParams = KdfParams {
    m_kib: 512 * 1024,
    t: 3,
    p: 4,
};

// The order: never below 256 MiB and 3 passes, 4 lanes by default, a 256-bit key and a
// 32-byte salt. Checked when compiling.
const _: () = assert!(FLOOR.m_kib >= 256 * 1024 && FLOOR.t >= 3);
const _: () = assert!(DEFAULT.m_kib >= FLOOR.m_kib && DEFAULT.t >= FLOOR.t && DEFAULT.p == 4);
const _: () = assert!(KEY_LEN == 32 && SALT_LEN == 32);
// The ceiling is above what Patina writes and at most twice as high.
const _: () = assert!(
    CEILING.m_kib >= DEFAULT.m_kib
        && CEILING.t >= DEFAULT.t
        && CEILING.p >= DEFAULT.p
        && CEILING.m_kib <= 2 * DEFAULT.m_kib
        && CEILING.t <= 2 * DEFAULT.t
        && CEILING.p <= 2 * DEFAULT.p
);

/// The largest values a header may ask for: twice what Patina writes ([`DEFAULT`]), so a later
/// version can raise its own by half before this has to move, and no more. A damaged or hostile
/// header must not make Patina allocate gigabytes or compute for minutes before the key is
/// checked: 1 GiB, 6 passes, 8 lanes (about four times the work of [`DEFAULT`]).
pub const CEILING: KdfParams = KdfParams {
    m_kib: 1024 * 1024,
    t: 6,
    p: 8,
};

/// The parameters a vault is read and written with: the floor below which a header is
/// refused and the target for new and upgraded vaults. Tests use small ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub floor: KdfParams,
    pub target: KdfParams,
}

impl Policy {
    pub const CURRENT: Policy = Policy {
        floor: FLOOR,
        target: DEFAULT,
    };

    /// Whether a header's parameters may be used at all.
    pub fn acceptable(&self, params: KdfParams) -> bool {
        params.m_kib >= self.floor.m_kib
            && params.t >= self.floor.t
            && params.p >= self.floor.p.max(1)
            && within_ceiling(params)
            && params.m_kib >= 8 * params.p
    }

    /// Whether a vault with these parameters is to be encrypted again with the target.
    pub fn weaker_than_target(&self, params: KdfParams) -> bool {
        params.m_kib < self.target.m_kib || params.t < self.target.t
    }
}

/// Whether `params` ask for no more than [`CEILING`].
pub fn within_ceiling(params: KdfParams) -> bool {
    params.m_kib <= CEILING.m_kib && params.t <= CEILING.t && params.p <= CEILING.p
}

/// Why no key came out.
#[derive(Debug)]
pub enum KdfError {
    /// The memory for Argon2 could not be had.
    Memory,
    /// Parameters Argon2 refuses (not reached with checked parameters).
    Params,
}

/// Argon2id of `password` with `salt`, into locked memory.
pub fn argon2id(
    password: &Password,
    salt: &[u8; SALT_LEN],
    params: KdfParams,
) -> Result<LockedBytes, KdfError> {
    let argon_params = Params::new(params.m_kib, params.t, params.p, Some(KEY_LEN))
        .map_err(|_| KdfError::Params)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params.clone());
    let count = argon_params.block_count();
    // The working memory is reserved without aborting on failure, and wiped afterwards
    // (argon2's own allocating call leaves it to the allocator unwiped).
    let mut blocks: Vec<Block> = Vec::new();
    blocks
        .try_reserve_exact(count)
        .map_err(|_| KdfError::Memory)?;
    blocks.resize(count, Block::default());
    let mut out = LockedBytes::zeroed(KEY_LEN);
    let result = argon.hash_password_into_with_memory(
        password.as_bytes(),
        salt,
        out.as_mut_slice(),
        &mut blocks,
    );
    for block in &mut blocks {
        block.zeroize();
    }
    result.map_err(|_| KdfError::Params)?;
    Ok(out)
}

struct KeyLen;

impl hkdf::KeyType for KeyLen {
    fn len(&self) -> usize {
        KEY_LEN
    }
}

/// The vault key: HKDF-SHA-512 over the Argon2 output and, with a security key, its
/// `hmac-secret` answer. `info` names the vault format and whether a security key takes part.
pub fn vault_key(argon: &LockedBytes, fido: Option<&LockedBytes>) -> LockedBytes {
    let mut ikm = LockedBytes::zeroed(argon.len() + fido.map_or(0, LockedBytes::len));
    ikm.as_mut_slice()[..argon.len()].copy_from_slice(argon.as_slice());
    if let Some(fido) = fido {
        ikm.as_mut_slice()[argon.len()..].copy_from_slice(fido.as_slice());
    }
    let info: &[u8] = if fido.is_some() {
        b"vault key: password and security key"
    } else {
        b"vault key: password"
    };
    let prk =
        hkdf::Salt::new(hkdf::HKDF_SHA512, b"patina secrets vault v1").extract(ikm.as_slice());
    let mut key = LockedBytes::zeroed(KEY_LEN);
    // 32 bytes are far below HKDF-SHA-512's output limit: neither step can fail.
    let filled = prk
        .expand(&[info], KeyLen)
        .and_then(|okm| okm.fill(key.as_mut_slice()));
    debug_assert!(filled.is_ok());
    key
}

/// Fills `buf` with random bytes from the kernel (`getrandom(2)`, blocking until the pool is
/// initialised, which it is long before a desktop session starts).
pub fn os_random(buf: &mut [u8]) -> io::Result<()> {
    let mut filled = 0;
    while filled < buf.len() {
        let rest = &mut buf[filled..];
        // SAFETY: `rest` is valid for writes of its length.
        let got = unsafe { libc::getrandom(rest.as_mut_ptr().cast(), rest.len(), 0) };
        if got < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        filled += got as usize;
    }
    Ok(())
}

/// A fresh random array from the kernel.
pub fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut out = [0u8; N];
    os_random(&mut out)?;
    Ok(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Small parameters for the tests of the vault (Argon2 itself is the crate's to test).
    pub const TEST_POLICY: Policy = Policy {
        floor: KdfParams {
            m_kib: 64,
            t: 1,
            p: 1,
        },
        target: KdfParams {
            m_kib: 128,
            t: 2,
            p: 2,
        },
    };

    #[test]
    fn the_current_parameters_meet_the_order() {
        // The order (at least 256 MiB, t >= 3, 4 lanes, 256-bit key, 32-byte salt) is checked
        // when compiling (the `const _` assertions next to the parameters).
        let policy = Policy::CURRENT;
        assert!(policy.acceptable(DEFAULT) && policy.acceptable(FLOOR));
        assert!(!policy.weaker_than_target(DEFAULT));
        assert!(policy.weaker_than_target(FLOOR));
    }

    #[test]
    fn parameters_below_the_floor_or_above_the_ceiling_are_refused() {
        let policy = Policy::CURRENT;
        let with = |m_kib, t, p| KdfParams { m_kib, t, p };
        for bad in [
            with(256 * 1024 - 1, 3, 4),
            with(256 * 1024, 2, 4),
            with(256 * 1024, 3, 0),
            with(0, 0, 0),
            with(1024 * 1024 + 1, 3, 4),
            with(512 * 1024, 7, 4),
            with(512 * 1024, 3, 9),
            // What the ceiling used to allow: 4 GiB for minutes.
            with(4 * 1024 * 1024, 16, 16),
            with(2 * 1024 * 1024, 3, 4),
            with(u32::MAX, u32::MAX, u32::MAX),
        ] {
            assert!(!policy.acceptable(bad), "{bad:?}");
        }
        assert!(policy.acceptable(with(1024 * 1024, 6, 8)));
        assert!(policy.acceptable(with(256 * 1024, 3, 1)));
    }

    #[test]
    fn argon2id_depends_on_every_input() {
        let params = KdfParams {
            m_kib: 64,
            t: 1,
            p: 1,
        };
        let pw = Password::new(b"correct horse");
        let salt = [1u8; SALT_LEN];
        let a = argon2id(&pw, &salt, params).unwrap();
        assert_eq!(a.len(), KEY_LEN);
        assert_eq!(
            a.as_slice(),
            argon2id(&pw, &salt, params).unwrap().as_slice()
        );
        let other_pw = argon2id(&Password::new(b"correct horsf"), &salt, params).unwrap();
        let other_salt = argon2id(&pw, &[2u8; SALT_LEN], params).unwrap();
        let other_t = argon2id(&pw, &salt, KdfParams { t: 2, ..params }).unwrap();
        let other_m = argon2id(
            &pw,
            &salt,
            KdfParams {
                m_kib: 72,
                ..params
            },
        )
        .unwrap();
        let other_p = argon2id(&pw, &salt, KdfParams { p: 2, ..params }).unwrap();
        for other in [&other_pw, &other_salt, &other_t, &other_m, &other_p] {
            assert_ne!(a.as_slice(), other.as_slice());
        }
    }

    #[test]
    fn argon2id_is_the_rfc_9106_function() {
        // RFC 9106 section 5.3 (Argon2id, version 0x13), through the same crate, algorithm and
        // version as `argon2id` (the vector uses a secret and associated data, the vault not).
        let params = argon2::ParamsBuilder::new()
            .m_cost(32)
            .t_cost(3)
            .p_cost(4)
            .data(argon2::AssociatedData::new(&[4u8; 12]).unwrap())
            .output_len(32)
            .build()
            .unwrap();
        let mut blocks = vec![Block::default(); params.block_count()];
        let argon = Argon2::new_with_secret(&[3u8; 8], Algorithm::Argon2id, Version::V0x13, params)
            .unwrap();
        let mut out = [0u8; 32];
        argon
            .hash_password_into_with_memory(&[1u8; 32], &[2u8; 16], &mut out, &mut blocks)
            .unwrap();
        let expected = [
            0x0d, 0x64, 0x0d, 0xf5, 0x8d, 0x78, 0x76, 0x6c, 0x08, 0xc0, 0x37, 0xa3, 0x4a, 0x8b,
            0x53, 0xc9, 0xd0, 0x1e, 0xf0, 0x45, 0x2d, 0x75, 0xb6, 0x5e, 0xb5, 0x25, 0x20, 0xe9,
            0x6b, 0x01, 0xe6, 0x59,
        ];
        assert_eq!(out, expected);
    }

    #[test]
    fn both_factors_are_needed_for_the_key() {
        let argon = LockedBytes::from_slice(&[7u8; 32]);
        let fido = LockedBytes::from_slice(&[9u8; 32]);
        let both = vault_key(&argon, Some(&fido));
        let password_only = vault_key(&argon, None);
        let other_fido = vault_key(&argon, Some(&LockedBytes::from_slice(&[8u8; 32])));
        let other_argon = vault_key(&LockedBytes::from_slice(&[6u8; 32]), Some(&fido));
        assert_eq!(both.len(), KEY_LEN);
        for other in [&password_only, &other_fido, &other_argon] {
            assert_ne!(both.as_slice(), other.as_slice());
        }
        assert_eq!(both.as_slice(), vault_key(&argon, Some(&fido)).as_slice());
    }

    #[test]
    fn random_bytes_come_from_the_kernel_and_differ() {
        let a: [u8; 32] = random().unwrap();
        let b: [u8; 32] = random().unwrap();
        assert_ne!(a, b);
        assert_ne!(a, [0u8; 32]);
        let mut big = vec![0u8; 100_000];
        os_random(&mut big).unwrap();
        assert!(big.iter().filter(|b| **b == 0).count() < 2_000);
    }
}
