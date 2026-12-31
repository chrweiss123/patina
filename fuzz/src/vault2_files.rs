// SPDX-License-Identifier: GPL-3.0-or-later
//! The vault file of format 2 (`secrets/vault2/`), which someone with access to the disk may
//! have changed or written: no input panics, the Argon2id parameters of every lock are checked
//! before any key work (never run here), only an authentic file is opened, and the entry of a
//! decrypted record that decodes encodes back to exactly the same plaintext.

use crate::modules::secrets::vault2::fuzzing::{
    decode, encode, open_records, parse, KdfParams, LockedBytes, Policy, MAX_RECORD_PLAINTEXT,
};

/// Small parameters (as the tests of the vault use), so the seeds' locks are acceptable.
const POLICY: Policy = Policy {
    floor: KdfParams {
        mem_kib: 64,
        passes: 1,
        lanes: 1,
    },
    ceiling: KdfParams {
        mem_kib: 4096,
        passes: 4,
        lanes: 4,
    },
};

/// Input: the first byte picks what the rest is:
///
/// * 0: a vault key (32 bytes) and a whole vault file: the structure with its limits, then
///   the seal, the commitments, the ciphers and the entries with that key (the seed carries
///   the key of its file);
/// * 1: the plaintext of an entry: it decodes to one encoding only.
pub fn vault2(data: &[u8]) {
    let [mode, rest @ ..] = data else {
        return;
    };
    match mode % 2 {
        0 => {
            let Some((key, file)) = rest.split_first_chunk::<32>() else {
                return;
            };
            let Ok(parsed) = parse(file, &POLICY) else {
                return;
            };
            for slot in &parsed.slots {
                if let crate::modules::secrets::vault2::fuzzing::format::SlotKind::Password {
                    kdf,
                    ..
                } = &slot.header.kind
                {
                    assert!(POLICY.acceptable(*kdf));
                }
            }
            let _ = open_records(&parsed, &LockedBytes::from_slice(key));
        }
        _ => {
            if let Some((name, entry)) = decode(rest) {
                let again = encode(&name, &entry).expect("a decoded entry encodes");
                assert!(again.len() <= MAX_RECORD_PLAINTEXT);
                assert_eq!(again.as_slice(), rest, "one encoding");
            }
        }
    }
}
