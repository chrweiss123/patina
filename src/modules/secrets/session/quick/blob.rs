// SPDX-License-Identifier: GPL-3.0-or-later
//! The sealed blob of quick unlock: the file in the runtime folder, as bytes. Pure functions (no
//! files, no keyring), so the parser can be fuzzed and every refusal tested.
//!
//! ```text
//! "PTQ1" | u64 expiry (boot clock, seconds) | [16] blob id | sealed payload
//! payload = [32] vault key | u64 boot time of the last full unlock
//! ```
//!
//! The payload is sealed with XChaCha20-Poly1305 (with the key commitment of the vault's blobs)
//! under `Q`, the key the holder keeps. The associated data holds a prefix, the vault id, the
//! expiry and the boot id of this boot: a blob moved to another vault, with another expiry or
//! from another boot does not open. The expiry in the header is therefore authenticated even
//! though it is readable.

use zeroize::Zeroizing;

use super::super::super::vault::LockedBytes;
use super::super::super::vault2::aead::{self, Cipher, Context};
use super::super::super::vault2::crypto::random;
use super::super::super::vault2::Id;
use super::super::clock::BootTime;

const MAGIC: &[u8; 4] = b"PTQ1";
const AAD_PREFIX: &[u8] = b"patina quick unlock v1\0";
/// Header: magic, expiry on the boot clock (u64), blob id (16).
const HEADER_LEN: usize = 4 + 8 + 16;
/// The vault key and the boot time of the last full unlock.
const PAYLOAD_LEN: usize = 32 + 8;

/// The key and the time of the last full unlock, as a quick unlock gives them back.
pub struct Reopened {
    pub vault_key: LockedBytes,
    pub full_unlock: BootTime,
}

/// Why a blob did not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlobError {
    /// Expired.
    Gone,
    /// Not a blob of ours, changed, or not for this vault and boot.
    Failed,
}

fn aad(vault: &Id, expiry: u64, boot: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(AAD_PREFIX.len() + 16 + 8 + boot.len());
    aad.extend_from_slice(AAD_PREFIX);
    aad.extend_from_slice(vault);
    aad.extend_from_slice(&expiry.to_be_bytes());
    aad.extend_from_slice(boot.as_bytes());
    aad
}

fn parse_header(bytes: &[u8]) -> Option<(u64, Id)> {
    if bytes.len() <= HEADER_LEN || &bytes[..4] != MAGIC {
        return None;
    }
    let expiry = u64::from_be_bytes(bytes[4..12].try_into().ok()?);
    let id: Id = bytes[12..28].try_into().ok()?;
    Some((expiry, id))
}

/// When the blob ends (its header only: for the page; the real check is [`open`]).
pub fn expiry(bytes: &[u8]) -> Option<u64> {
    parse_header(bytes).map(|header| header.0)
}

/// The blob for `vault_key`, sealed under `q`, ending at `expires`.
pub fn seal(
    q: &[u8; 32],
    vault: &Id,
    vault_key: &[u8],
    full_unlock: BootTime,
    expires: BootTime,
    boot: &str,
) -> Option<Vec<u8>> {
    if vault_key.len() != 32 {
        return None;
    }
    let blob_id: Id = random().ok()?;
    let expiry = expires.as_secs();
    let mut payload = Zeroizing::new(Vec::with_capacity(PAYLOAD_LEN));
    payload.extend_from_slice(vault_key);
    payload.extend_from_slice(&full_unlock.as_secs().to_be_bytes());
    let aad = aad(vault, expiry, boot);
    let ctx = Context {
        vault_id: vault,
        id: &blob_id,
        aad: &aad,
    };
    let sealed = aead::seal(Cipher::XChaCha20Poly1305, &q[..], &ctx, &payload).ok()?;
    let mut file = Vec::with_capacity(HEADER_LEN + sealed.len());
    file.extend_from_slice(MAGIC);
    file.extend_from_slice(&expiry.to_be_bytes());
    file.extend_from_slice(&blob_id);
    file.extend_from_slice(&sealed);
    Some(file)
}

/// Opens `file` with `q` at `now`.
pub fn open(
    file: &[u8],
    q: &[u8; 32],
    vault: &Id,
    now: BootTime,
    boot: &str,
) -> Result<Reopened, BlobError> {
    let (expiry, blob_id) = parse_header(file).ok_or(BlobError::Failed)?;
    if now >= BootTime::from_secs(expiry) {
        return Err(BlobError::Gone);
    }
    let aad = aad(vault, expiry, boot);
    let ctx = Context {
        vault_id: vault,
        id: &blob_id,
        aad: &aad,
    };
    let payload = aead::open(Cipher::XChaCha20Poly1305, &q[..], &ctx, &file[HEADER_LEN..])
        .map_err(|_| BlobError::Failed)?;
    if payload.len() != PAYLOAD_LEN {
        return Err(BlobError::Failed);
    }
    let full = u64::from_be_bytes(payload[32..].try_into().map_err(|_| BlobError::Failed)?);
    Ok(Reopened {
        vault_key: LockedBytes::from_slice(&payload[..32]),
        full_unlock: BootTime::from_secs(full),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: Id = [3; 16];
    const Q: [u8; 32] = [9; 32];

    fn blob() -> Vec<u8> {
        seal(
            &Q,
            &ID,
            &[0x42; 32],
            BootTime::from_secs(100),
            BootTime::from_secs(500),
            "boot-a",
        )
        .unwrap()
    }

    #[test]
    fn a_blob_opens_only_with_its_key_vault_boot_and_before_its_expiry() {
        let file = blob();
        let back = open(&file, &Q, &ID, BootTime::from_secs(499), "boot-a").unwrap();
        assert_eq!(back.vault_key.as_slice(), &[0x42; 32]);
        assert_eq!(back.full_unlock, BootTime::from_secs(100));
        assert_eq!(expiry(&file), Some(500));
        let at = |q: &[u8; 32], id: &Id, now: u64, boot: &str| {
            open(&file, q, id, BootTime::from_secs(now), boot).err()
        };
        assert_eq!(at(&Q, &ID, 500, "boot-a"), Some(BlobError::Gone));
        assert_eq!(at(&[8; 32], &ID, 10, "boot-a"), Some(BlobError::Failed));
        assert_eq!(at(&Q, &[4; 16], 10, "boot-a"), Some(BlobError::Failed));
        assert_eq!(at(&Q, &ID, 10, "boot-b"), Some(BlobError::Failed));
    }

    #[test]
    fn a_changed_expiry_or_any_changed_byte_is_refused() {
        let file = blob();
        for at in 0..file.len() {
            let mut bad = file.clone();
            bad[at] ^= 1;
            let result = open(&bad, &Q, &ID, BootTime::from_secs(10), "boot-a");
            assert!(result.is_err(), "byte {at} changed and it still opened");
        }
        // An expiry made longer is caught by the seal, not only by the clock.
        let mut longer = file.clone();
        longer[4..12].copy_from_slice(&u64::MAX.to_be_bytes());
        assert_eq!(
            open(&longer, &Q, &ID, BootTime::from_secs(10), "boot-a").err(),
            Some(BlobError::Failed)
        );
    }

    #[test]
    fn short_and_foreign_input_is_refused_and_a_key_of_the_wrong_size_is_not_sealed() {
        for len in 0..=HEADER_LEN {
            assert!(open(&blob()[..len], &Q, &ID, BootTime::from_secs(1), "b").is_err());
        }
        assert!(open(b"PTQ2....", &Q, &ID, BootTime::from_secs(1), "b").is_err());
        assert!(seal(
            &Q,
            &ID,
            &[0; 31],
            BootTime::from_secs(1),
            BootTime::from_secs(2),
            "b"
        )
        .is_none());
        assert_eq!(expiry(b"PTQ1"), None);
    }
}
