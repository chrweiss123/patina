// SPDX-License-Identifier: GPL-3.0-or-later
//! The recovery code: 256 random bits, shown once as 14 groups of four base32 characters (RFC
//! 4648 alphabet, upper case): 52 characters of key (the last four bits are zero) and four of
//! checksum, the first 20 bits of SHA-512 over a label and the key. A typo is found by the
//! checksum before any unlocking is tried. The key is the input of the recovery lock's HKDF;
//! it needs no slow hash because it is not a password but 256 bits of randomness.

use aws_lc_rs::digest;
use zeroize::Zeroizing;

use super::super::vault::LockedBytes;
use super::crypto::{random, KEY_LEN};
use super::Error;

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const KEY_CHARS: usize = 52;
const SUM_CHARS: usize = 4;
const LABEL: &[u8] = b"patina vault v2 recovery code checksum\0";

/// A recovery code. Never printed; [`RecoveryCode::to_text`] is the one way to show it.
pub struct RecoveryCode(LockedBytes);

impl std::fmt::Debug for RecoveryCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryCode(<hidden>)")
    }
}

fn checksum(key: &[u8]) -> [u8; 3] {
    let mut context = digest::Context::new(&digest::SHA512);
    context.update(LABEL);
    context.update(key);
    let digest = context.finish();
    let d = digest.as_ref();
    [d[0], d[1], d[2] & 0xf0]
}

/// `bits` (a multiple of 5 up to the length of `bytes` * 8, zero-padded) as base32 characters.
fn encode_bits(bytes: &[u8], chars: usize, out: &mut Zeroizing<String>) {
    let mut acc: u32 = 0;
    let mut have = 0;
    let mut produced = 0;
    for byte in bytes.iter().copied().chain(std::iter::repeat(0)) {
        acc = (acc << 8) | u32::from(byte);
        have += 8;
        while have >= 5 && produced < chars {
            have -= 5;
            out.push(char::from(ALPHABET[((acc >> have) & 31) as usize]));
            produced += 1;
        }
        acc &= (1 << have) - 1;
        if produced == chars {
            return;
        }
    }
}

impl RecoveryCode {
    pub fn generate() -> Result<RecoveryCode, Error> {
        let bytes: Zeroizing<[u8; KEY_LEN]> = Zeroizing::new(random()?);
        Ok(RecoveryCode(LockedBytes::from_slice(&*bytes)))
    }

    pub(super) fn bytes(&self) -> &[u8] {
        self.0.as_slice()
    }

    /// The code as shown: groups of four, joined with `-`.
    pub fn to_text(&self) -> Zeroizing<String> {
        let mut plain = Zeroizing::new(String::with_capacity(KEY_CHARS + SUM_CHARS));
        encode_bits(self.bytes(), KEY_CHARS, &mut plain);
        encode_bits(&checksum(self.bytes()), SUM_CHARS, &mut plain);
        let mut grouped = Zeroizing::new(String::with_capacity(KEY_CHARS + SUM_CHARS + 14));
        for (i, c) in plain.chars().enumerate() {
            if i > 0 && i % 4 == 0 {
                grouped.push('-');
            }
            grouped.push(c);
        }
        grouped
    }

    /// Reads a code as typed: blanks and dashes are ignored, lower case is fine. A wrong
    /// length, a character outside the alphabet and a failed checksum are [`Error::RecoveryCode`].
    pub fn parse(text: &str) -> Result<RecoveryCode, Error> {
        let mut chars = Zeroizing::new(Vec::with_capacity(KEY_CHARS + SUM_CHARS));
        for c in text.chars().filter(|c| !c.is_whitespace() && *c != '-') {
            let c = c.to_ascii_uppercase();
            let value = ALPHABET
                .iter()
                .position(|a| char::from(*a) == c)
                .ok_or(Error::RecoveryCode)?;
            chars.push(value as u8);
        }
        if chars.len() != KEY_CHARS + SUM_CHARS {
            return Err(Error::RecoveryCode);
        }
        let mut bytes = Zeroizing::new([0u8; 33]);
        let mut acc: u32 = 0;
        let mut have = 0;
        let mut at = 0;
        for value in &chars[..KEY_CHARS] {
            acc = (acc << 5) | u32::from(*value);
            have += 5;
            if have >= 8 {
                have -= 8;
                bytes[at] = (acc >> have) as u8;
                at += 1;
                acc &= (1 << have) - 1;
            }
        }
        // 52 * 5 = 260 bits: 32 bytes and four padding bits, which must be zero.
        if acc != 0 || at != KEY_LEN {
            return Err(Error::RecoveryCode);
        }
        let code = RecoveryCode(LockedBytes::from_slice(&bytes[..KEY_LEN]));
        let mut expected = Zeroizing::new(String::new());
        encode_bits(&checksum(code.bytes()), SUM_CHARS, &mut expected);
        let given: String = chars[KEY_CHARS..]
            .iter()
            .map(|v| char::from(ALPHABET[usize::from(*v)]))
            .collect();
        (given == *expected)
            .then_some(code)
            .ok_or(Error::RecoveryCode)
    }
}
