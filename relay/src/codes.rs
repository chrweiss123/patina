//! Random values and their text forms: access keys, invitation codes, hashes.
//!
//! Access keys and invitation codes are 256 and 160 random bits, so a plain SHA-384 (with a
//! label per kind) is enough to store them: nobody can search such a space, a slow password
//! hash would add nothing. Only the hashes ever reach the disk.

use aws_lc_rs::digest;
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub const HASH_LEN: usize = 48;
pub type Hash = [u8; HASH_LEN];

const ACCESS_KEY_PREFIX: &str = "prk1-";
const KEY_LABEL: &[u8] = b"patina-relay access key v1\0";
const INVITE_LABEL: &[u8] = b"patina-relay invitation v1\0";

pub fn random<const N: usize>() -> Zeroizing<[u8; N]> {
    let mut out = Zeroizing::new([0u8; N]);
    SystemRandom::new()
        .fill(out.as_mut())
        .expect("the system random generator failed");
    out
}

fn sha384(label: &[u8], data: &[u8]) -> Hash {
    let mut ctx = digest::Context::new(&digest::SHA384);
    ctx.update(label);
    ctx.update(data);
    ctx.finish().as_ref().try_into().expect("48 bytes")
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

pub fn parse_hash(text: &str) -> Option<Hash> {
    unhex(text)?.try_into().ok()
}

/// Ids name access keys in the config, the store and the log: short and harmless.
pub fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

/// A new access key: its text (shown once) and its hash (stored).
pub fn new_access_key() -> (Zeroizing<String>, Hash) {
    let raw = random::<32>();
    let text = Zeroizing::new(format!("{ACCESS_KEY_PREFIX}{}", hex(raw.as_ref())));
    (text, sha384(KEY_LABEL, raw.as_ref()))
}

pub fn access_key_hash(raw: &[u8]) -> Hash {
    sha384(KEY_LABEL, raw)
}

/// The raw 32 bytes of an access key given as text.
pub fn parse_access_key(text: &str) -> Option<Zeroizing<Vec<u8>>> {
    let raw = Zeroizing::new(unhex(text.trim().strip_prefix(ACCESS_KEY_PREFIX)?)?);
    (raw.len() == 32).then_some(raw)
}

const BASE32: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// A new invitation code: text to type (groups of four, no 0/O/1/l) and its hash.
pub fn new_invite_code() -> (Zeroizing<String>, Hash) {
    let raw = random::<20>();
    let mut text = Zeroizing::new(String::new());
    let mut bits = 0u32;
    let mut acc = 0u32;
    for &byte in raw.iter() {
        acc = (acc << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            if !text.is_empty() && (text.len() + 1).is_multiple_of(5) {
                text.push('-');
            }
            text.push(BASE32[((acc >> bits) & 31) as usize] as char);
        }
    }
    let hash = invite_hash(&text).expect("own code");
    (text, hash)
}

/// The hash of a typed invitation code; case, spaces and dashes do not matter.
pub fn invite_hash(typed: &str) -> Option<Hash> {
    let mut clean = Zeroizing::new(Vec::with_capacity(32));
    for c in typed.chars() {
        match c.to_ascii_lowercase() {
            '-' | ' ' => {}
            c if BASE32.contains(&(c as u8)) && c.is_ascii() => clean.push(c as u8),
            _ => return None,
        }
    }
    (clean.len() == 32).then(|| sha384(INVITE_LABEL, &clean))
}

/// Whether `hash` is one of `known`, comparing every entry in constant time.
pub fn find<'a, T>(hash: &Hash, known: impl IntoIterator<Item = (&'a Hash, T)>) -> Option<T> {
    let mut found = None;
    for (candidate, value) in known {
        if bool::from(candidate.ct_eq(hash)) && found.is_none() {
            found = Some(value);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha384_matches_the_fips_180_test_vector() {
        // FIPS 180-2, appendix D.1: SHA-384("abc").
        assert_eq!(
            hex(&sha384(b"", b"abc")),
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed\
             8086072ba1e7cc2358baeca134c825a7"
        );
    }

    #[test]
    fn access_keys_round_trip_and_hash_to_what_was_stored() {
        let (text, hash) = new_access_key();
        let raw = parse_access_key(&text).unwrap();
        assert_eq!(access_key_hash(&raw), hash);
        assert!(parse_access_key("prk1-00").is_none());
        assert!(parse_access_key(&text[5..]).is_none());
    }

    #[test]
    fn invite_codes_tolerate_case_and_spacing() {
        let (code, hash) = new_invite_code();
        assert_eq!(code.len(), 39);
        assert_eq!(
            invite_hash(&code.to_uppercase().replace('-', " ")),
            Some(hash)
        );
        assert_eq!(invite_hash("abcd"), None);
        assert_eq!(invite_hash(&format!("0{}", &code[1..])), None);
        let other = if code.starts_with('b') { "c" } else { "b" };
        assert_ne!(invite_hash(&format!("{other}{}", &code[1..])), Some(hash));
    }

    #[test]
    fn find_compares_all_entries() {
        let a = [1u8; HASH_LEN];
        let b = [2u8; HASH_LEN];
        let list = [(a, "a"), (b, "b")];
        assert_eq!(find(&b, list.iter().map(|(h, v)| (h, *v))), Some("b"));
        assert_eq!(
            find(&[3u8; HASH_LEN], list.iter().map(|(h, v)| (h, *v))),
            None
        );
        assert!(valid_id("laptop-1") && !valid_id("a b") && !valid_id(""));
    }
}
