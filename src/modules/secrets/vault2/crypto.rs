// SPDX-License-Identifier: GPL-3.0-or-later
//! The two keyed hashes of the format and the random numbers: HKDF-SHA-512 (RFC 5869 with
//! SHA-512), HMAC-SHA-512 (RFC 2104, FIPS 198-1) and the kernel's random bytes. Both hashes
//! come from AWS-LC (the library Patina's TLS uses already); the comparison of a tag is the
//! library's constant-time one.

use aws_lc_rs::{hkdf, hmac};

use super::super::vault::os_random;
use super::Error;

/// Length of every key in the format (256 bits).
pub const KEY_LEN: usize = 32;
/// Length of an HMAC-SHA-512 tag.
pub const TAG_LEN: usize = 64;

struct Len(usize);

impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

/// HKDF-SHA-512 (extract with `salt`, expand with `info` pieces joined) into `out`
/// (at most 255 * 64 bytes; every use here asks for 32).
pub fn hkdf_sha512(salt: &[u8], ikm: &[u8], info: &[&[u8]], out: &mut [u8]) {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA512, salt).extract(ikm);
    // The only failure is a request above the limit, which no caller makes.
    let filled = prk
        .expand(info, Len(out.len()))
        .and_then(|okm| okm.fill(out));
    assert!(filled.is_ok(), "HKDF output length is within the limit");
}

/// HMAC-SHA-512 over the pieces, one after the other.
pub fn hmac_sha512(key: &[u8], parts: &[&[u8]]) -> [u8; TAG_LEN] {
    let key = hmac::Key::new(hmac::HMAC_SHA512, key);
    let mut context = hmac::Context::with_key(&key);
    for part in parts {
        context.update(part);
    }
    let mut out = [0u8; TAG_LEN];
    out.copy_from_slice(context.sign().as_ref());
    out
}

/// Whether `tag` is the HMAC-SHA-512 of the pieces (constant time in the tag).
pub fn hmac_sha512_verify(key: &[u8], parts: &[&[u8]], tag: &[u8]) -> bool {
    let expected = hmac_sha512(key, parts);
    tag.len() == TAG_LEN
        && aws_lc_rs::constant_time::verify_slices_are_equal(&expected, tag).is_ok()
}

/// A fresh random array from the kernel (`getrandom(2)`).
pub fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut out = [0u8; N];
    os_random(&mut out).map_err(|_| Error::Random)?;
    Ok(out)
}
