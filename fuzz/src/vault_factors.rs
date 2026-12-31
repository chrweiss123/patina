// SPDX-License-Identifier: GPL-3.0-or-later
//! What the vault keeps about a second factor and about quick unlock in files that someone with
//! access to the disk may have changed: the descriptor of a security key in a lock's header
//! (`session/factors.rs`) and the sealed blob of quick unlock (`session/quick/blob.rs`). No input
//! panics; a descriptor has one encoding only; a blob opens only with its key, vault and boot,
//! and a blob with any byte changed never opens.

use crate::modules::secrets::session::clock::BootTime;
use crate::modules::secrets::session::factors::Fido2Descriptor;
use crate::modules::secrets::session::quick::blob;

const KEY: [u8; 32] = [7; 32];
const VAULT: [u8; 16] = [1; 16];

/// Input: the first byte picks what the rest is:
///
/// * 0: a descriptor: if it decodes it encodes back to the same bytes;
/// * 1: a blob file: parsing and opening never panic (the seed is a valid blob of the key,
///   vault and boot named above);
/// * 2: a vault key (32 bytes, the rest picks a position): it is sealed, opens again to the
///   same key, and a blob with the byte at that position changed does not open.
pub fn vault_factors(data: &[u8]) {
    let [mode, rest @ ..] = data else {
        return;
    };
    match mode % 3 {
        0 => {
            if let Some(descriptor) = Fido2Descriptor::decode(rest) {
                assert_eq!(descriptor.encode(), rest, "one encoding");
                assert!(
                    !descriptor.credential.id.is_empty() && descriptor.credential.id.len() <= 900
                );
            }
        }
        1 => {
            let _ = blob::expiry(rest);
            let _ = blob::open(rest, &KEY, &VAULT, BootTime::from_secs(10), "boot");
        }
        _ => {
            let Some((key, position)) = rest.split_first_chunk::<32>() else {
                return;
            };
            let Some(file) = blob::seal(
                &KEY,
                &VAULT,
                key,
                BootTime::from_secs(5),
                BootTime::from_secs(100),
                "boot",
            ) else {
                return;
            };
            let back = blob::open(&file, &KEY, &VAULT, BootTime::from_secs(10), "boot")
                .expect("a blob opens with its key");
            assert_eq!(back.vault_key.as_slice(), key);
            let at = position.iter().fold(0usize, |n, b| {
                n.wrapping_mul(31).wrapping_add(usize::from(*b))
            }) % file.len();
            let mut changed = file;
            changed[at] ^= 0x01;
            assert!(
                blob::open(&changed, &KEY, &VAULT, BootTime::from_secs(10), "boot").is_err(),
                "a blob with byte {at} changed opened"
            );
        }
    }
}
