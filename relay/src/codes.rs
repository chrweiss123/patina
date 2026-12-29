//! Random values and their text forms: invitation codes, admin codes, hashes, hex.
//!
//! Invitation codes are 160 random bits, so a plain SHA-384 (with a label) is enough to store
//! them: nobody can search such a space, a slow password hash would add nothing. Only the
//! hashes ever reach the disk. Admin codes (125 random bits, Crockford base32) are stored the
//! same way under their own label. Access keys are `patina_link::AccessKey`; the relay stores only
//! their verifiers (a hash of the public key).

use aws_lc_rs::digest;
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub const HASH_LEN: usize = 48;
pub type Hash = [u8; HASH_LEN];

const INVITE_LABEL: &[u8] = b"patina-relay invitation v1\0";
const ADMIN_LABEL: &[u8] = b"patina-relay admin code v1\0";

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

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    // Hex digits only: `from_str_radix` alone would take a leading `+`.
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// A hash or verifier of `N` bytes from its hex form.
pub fn parse_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    unhex(text)?.try_into().ok()
}

/// Ids name access keys in the config, the store and the log: short and harmless.
pub fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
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

/// Crockford's base32 alphabet (no I, L, O, U).
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Characters of an admin code: 25 × 5 = 125 random bits.
pub const ADMIN_CODE_CHARS: usize = 25;

/// A new one-time admin code: 25 Crockford base32 characters in five groups of five
/// (`ABCDE-FGHJK-…`), 125 bits from the system random generator, and its hash.
pub fn new_admin_code() -> (Zeroizing<String>, Hash) {
    // 256 is a multiple of 32: every byte gives five uniform bits.
    let raw = random::<ADMIN_CODE_CHARS>();
    let mut text = Zeroizing::new(String::with_capacity(ADMIN_CODE_CHARS + 4));
    for (i, &byte) in raw.iter().enumerate() {
        if i > 0 && i % 5 == 0 {
            text.push('-');
        }
        text.push(CROCKFORD[usize::from(byte & 31)] as char);
    }
    let hash = admin_code_hash(&text).expect("own code");
    (text, hash)
}

/// The 25 characters of a typed admin code in canonical form (upper case, without spaces and
/// dashes; Crockford's look-alikes `O` → `0`, `I`/`L` → `1`), or `None` when it is no code.
pub fn normalize_admin_code(typed: &str) -> Option<Zeroizing<String>> {
    let mut clean = Zeroizing::new(String::with_capacity(ADMIN_CODE_CHARS));
    for c in typed.chars() {
        let c = match c.to_ascii_uppercase() {
            '-' | ' ' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            c if c.is_ascii() && CROCKFORD.contains(&(c as u8)) => c,
            _ => return None,
        };
        if clean.len() == ADMIN_CODE_CHARS {
            return None;
        }
        clean.push(c);
    }
    (clean.len() == ADMIN_CODE_CHARS).then_some(clean)
}

/// The hash of a typed admin code (see [`normalize_admin_code`]).
pub fn admin_code_hash(typed: &str) -> Option<Hash> {
    let clean = normalize_admin_code(typed)?;
    Some(sha384(ADMIN_LABEL, clean.as_bytes()))
}

/// Whether `hash` is one of `known`, comparing every entry in constant time.
pub fn find<'a, const N: usize, T>(
    hash: &[u8; N],
    known: impl IntoIterator<Item = (&'a [u8; N], T)>,
) -> Option<T> {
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
    fn admin_codes_are_125_bits_in_five_groups() {
        let (code, hash) = new_admin_code();
        assert_eq!(code.len(), 29);
        let groups: Vec<&str> = code.split('-').collect();
        assert_eq!(groups.len(), 5);
        assert!(groups
            .iter()
            .all(|g| g.len() == 5 && g.bytes().all(|b| CROCKFORD.contains(&b))));
        // Case, spaces, dashes and Crockford's look-alikes do not matter.
        assert_eq!(
            admin_code_hash(&code.to_lowercase().replace('-', " ")),
            Some(hash)
        );
        let look_alike = code.replace('0', "o").replace('1', "l");
        assert_eq!(admin_code_hash(&look_alike), Some(hash));
        // Too short, too long, foreign characters: no code.
        assert_eq!(admin_code_hash(&code[..28]), None);
        assert_eq!(admin_code_hash(&format!("{}A", code.as_str())), None);
        assert_eq!(admin_code_hash(&format!("U{}", &code[1..])), None);
        assert_eq!(admin_code_hash(&format!("ä{}", &code[1..])), None);
        // Another label than invitations: an invitation hash never matches an admin code.
        assert_ne!(Some(hash), invite_hash(&code));
        assert_ne!(new_admin_code().1, hash);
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

    #[test]
    fn hex_takes_hex_digits_only() {
        assert_eq!(unhex("00fFa9"), Some(vec![0, 255, 169]));
        assert_eq!(unhex(""), Some(vec![]));
        for bad in ["+1", "+f00", "-1", "0x", " 1", "1", "zz", "ä"] {
            assert_eq!(unhex(bad), None, "{bad}");
        }
        assert_eq!(parse_hex::<1>("+a"), None);
    }
}
