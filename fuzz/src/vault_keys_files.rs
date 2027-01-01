// SPDX-License-Identifier: GPL-3.0-or-later
//! The file that keeps the keys of the KeePass files beside the vault
//! (`secrets/vault2/keyfile.rs`), which someone with access to the disk may have changed: no
//! input panics, only a file sealed for this vault with this vault key opens, and a plaintext
//! that decodes encodes back to exactly the same bytes.

use crate::modules::secrets::vault2::fuzzing::LockedBytes;
use crate::modules::secrets::vault2::keyfile::{decode, encode, open, MAX_FILE};

/// Input: the first byte picks what the rest is:
///
/// * 0: a vault key (32 bytes), a vault id (16 bytes) and a whole key file (the seed carries the
///   key and the id of its file): the file opens, or is refused, and what opens is well-formed;
/// * 1: the plaintext of a key file: it decodes to one encoding only.
pub fn vault_keys(data: &[u8]) {
    let [mode, rest @ ..] = data else {
        return;
    };
    match mode % 2 {
        0 => {
            let Some((key, rest)) = rest.split_first_chunk::<32>() else {
                return;
            };
            let Some((id, file)) = rest.split_first_chunk::<16>() else {
                return;
            };
            if let Ok(keys) = open(file, id, &LockedBytes::from_slice(key)) {
                assert!(file.len() <= MAX_FILE);
                assert!(encode(&keys).is_some(), "what opens is writable again");
            }
        }
        _ => {
            if let Some(keys) = decode(rest) {
                let again = encode(&keys).expect("decoded keys encode");
                assert_eq!(again.as_slice(), rest, "one encoding");
            }
        }
    }
}
