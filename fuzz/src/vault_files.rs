// SPDX-License-Identifier: GPL-3.0-or-later
//! The vault file of Patina Secrets (`secrets/format.rs`), which someone with access to the
//! disk may have changed or written: no input panics, the Argon2 parameters are checked before
//! any key work (never run here), only an authentic file is decrypted, and decrypted entries
//! that decode encode back to exactly the same plaintext (one encoding per vault).

use crate::modules::secrets::vault::fuzzing::{
    decode_entries, encode_entries, open, parse, KdfParams, LockedBytes, Policy, MAX_ENTRIES,
    MAX_PLAINTEXT,
};

/// Small parameters (as the tests of the vault use), so the seeds' header is acceptable.
const POLICY: Policy = Policy {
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

/// What decodes encodes back to the same bytes.
fn round_trip(plaintext: &LockedBytes) {
    let Some(entries) = decode_entries(plaintext) else {
        return;
    };
    assert!(entries.len() <= MAX_ENTRIES);
    match encode_entries(&entries) {
        Some(again) => assert_eq!(again.as_slice(), plaintext.as_slice(), "one encoding"),
        None => assert!(plaintext.len() > MAX_PLAINTEXT),
    }
}

/// Input: the first byte picks what the rest is:
///
/// * 0: a key (32 bytes) and a whole vault file: the header with its limits, then the
///   decryption with that key (the seed carries the key of its file) and the entries;
/// * 1: a decrypted plaintext: the entries.
pub fn vault(data: &[u8]) {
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
            assert!(POLICY.acceptable(parsed.header.kdf));
            if let Ok(plaintext) = open(&LockedBytes::from_slice(key), &parsed) {
                round_trip(&plaintext);
            }
        }
        _ => round_trip(&LockedBytes::from_slice(rest)),
    }
}
