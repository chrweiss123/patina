// SPDX-License-Identifier: GPL-3.0-or-later
//! The password-hashing part of the format: Argon2id (RFC 9106, version 1.3) with the presets,
//! the floors every read and write enforces, and the timing of a preset on this machine.
//!
//! Presets (memory x passes; the lanes come from the cores of the machine, at most 4, and are
//! stored with the lock):
//!
//! | preset   | memory   | passes |                          |
//! |----------|----------|--------|--------------------------|
//! | Standard | 256 MiB  | 3      |                          |
//! | High     | 1 GiB    | 4      | the default of new vaults |
//! | Maximum  | 2 GiB    | 6      |                          |
//! | Custom   | your own | your own | never below the floor   |
//!
//! The floor (no vault is written or read below it) is 64 MiB with 3 passes. The ceiling is
//! what a header may ask for before the key is checked: 4 GiB, 16 passes, 8 lanes, so a
//! hostile file cannot make Patina allocate or compute without bound.

use std::time::{Duration, Instant};

use argon2::{Algorithm, Argon2, Block, Params, Version};
use zeroize::Zeroize;

use super::super::vault::{LockedBytes, Password};
use super::crypto::{random, KEY_LEN};
use super::Error;

pub const SALT_LEN: usize = 32;
/// Argon2id version 1.3, the id in the file.
pub const KDF_ARGON2ID_V13: u8 = 1;
/// Memory kept free for the rest of the system when parameters are checked against the RAM.
const RESERVE_KIB: u64 = 128 * 1024;

/// Argon2id parameters as stored with a password lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory in KiB.
    pub mem_kib: u32,
    pub passes: u32,
    pub lanes: u32,
}

/// The presets of the "Protection" page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Standard,
    High,
    Maximum,
    Custom(KdfParams),
}

impl Preset {
    pub const DEFAULT: Preset = Preset::High;

    /// The parameters; `lanes` as [`lanes_here`] says for new locks.
    pub fn params(self, lanes: u32) -> KdfParams {
        match self {
            Preset::Standard => KdfParams {
                mem_kib: 256 * 1024,
                passes: 3,
                lanes,
            },
            Preset::High => KdfParams {
                mem_kib: 1024 * 1024,
                passes: 4,
                lanes,
            },
            Preset::Maximum => KdfParams {
                mem_kib: 2 * 1024 * 1024,
                passes: 6,
                lanes,
            },
            Preset::Custom(params) => params,
        }
    }
}

/// The lanes for new locks: the cores of this machine, at most 4 (and at least 1).
pub fn lanes_here() -> u32 {
    std::thread::available_parallelism()
        .map_or(1, |n| u32::try_from(n.get()).unwrap_or(4))
        .clamp(1, 4)
}

/// The limits parameters are read and written within.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub floor: KdfParams,
    pub ceiling: KdfParams,
}

impl Policy {
    /// 64 MiB x 3 passes at the least; 4 GiB x 16 passes x 8 lanes at the most.
    pub const CURRENT: Policy = Policy {
        floor: KdfParams {
            mem_kib: 64 * 1024,
            passes: 3,
            lanes: 1,
        },
        ceiling: KdfParams {
            mem_kib: 4 * 1024 * 1024,
            passes: 16,
            lanes: 8,
        },
    };

    pub fn acceptable(&self, p: KdfParams) -> bool {
        p.mem_kib >= self.floor.mem_kib
            && p.passes >= self.floor.passes
            && p.lanes >= self.floor.lanes.max(1)
            && p.mem_kib <= self.ceiling.mem_kib
            && p.passes <= self.ceiling.passes
            && p.lanes <= self.ceiling.lanes
            && u64::from(p.mem_kib) >= 8 * u64::from(p.lanes)
    }
}

/// Free memory of the machine in KiB (`MemAvailable`); `None` where it cannot be read.
fn available_kib() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info
        .lines()
        .find(|line| line.starts_with("MemAvailable:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// Refuses parameters whose memory the machine cannot give (a clear error beforehand: an
/// allocation that "succeeds" under memory overcommit and then gets the process killed is the
/// worse failure).
pub fn check_memory(p: KdfParams) -> Result<(), Error> {
    let needed = u64::from(p.mem_kib);
    match available_kib() {
        Some(available) if needed + RESERVE_KIB > available => Err(Error::Memory {
            needed_mib: u32::try_from(needed / 1024).unwrap_or(u32::MAX),
            available_mib: Some(u32::try_from(available / 1024).unwrap_or(u32::MAX)),
        }),
        _ => Ok(()),
    }
}

/// Argon2id of `password` and `salt` into `out` (its length is the hash length).
pub fn argon2id_into(
    password: &[u8],
    salt: &[u8],
    p: KdfParams,
    out: &mut [u8],
) -> Result<(), Error> {
    let params =
        Params::new(p.mem_kib, p.passes, p.lanes, Some(out.len())).map_err(|_| Error::Params)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params.clone());
    let count = params.block_count();
    // Reserved without aborting on failure, and wiped afterwards (the crate's own allocating
    // call leaves the memory to the allocator unwiped).
    let mut blocks: Vec<Block> = Vec::new();
    blocks.try_reserve_exact(count).map_err(|_| Error::Memory {
        needed_mib: p.mem_kib / 1024,
        available_mib: available_kib().map(|k| u32::try_from(k / 1024).unwrap_or(u32::MAX)),
    })?;
    blocks.resize(count, Block::default());
    let result = argon.hash_password_into_with_memory(password, salt, out, &mut blocks);
    for block in &mut blocks {
        block.zeroize();
    }
    result.map_err(|_| Error::Params)
}

/// The 32 bytes Argon2id makes of the password: locked memory, wiped on drop. Checks the
/// parameters against `policy` and the machine's memory first.
pub fn derive(
    password: &Password,
    salt: &[u8; SALT_LEN],
    p: KdfParams,
    policy: &Policy,
) -> Result<LockedBytes, Error> {
    if !policy.acceptable(p) {
        return Err(Error::Params);
    }
    check_memory(p)?;
    let mut out = LockedBytes::zeroed(KEY_LEN);
    argon2id_into(password.as_bytes(), salt, p, out.as_mut_slice())?;
    Ok(out)
}

/// How long one Argon2id run with `p` takes on this machine (the number the Protection page
/// shows: "Unlocking takes about 0.8 s on this device"). Allocates the memory for real.
pub fn calibrate(p: KdfParams, policy: &Policy) -> Result<Duration, Error> {
    if !policy.acceptable(p) {
        return Err(Error::Params);
    }
    check_memory(p)?;
    let salt: [u8; SALT_LEN] = random()?;
    let mut out = LockedBytes::zeroed(KEY_LEN);
    let start = Instant::now();
    argon2id_into(b"calibration", &salt, p, out.as_mut_slice())?;
    Ok(start.elapsed())
}
