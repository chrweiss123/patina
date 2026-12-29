//! The one-time admin code of a relay: `patina-relay init` (and later `patina-relay
//! admin-code`) prints it once; entered in Patina it authorizes `Genesis` or `AdminByCode`.
//!
//! 25 characters of the Crockford base32 alphabet (125 bits from the operating system's random
//! numbers) in five groups of five. Parsing ignores case, spaces and hyphens and reads `O` as 0
//! and `I`/`L` as 1 (Crockford); anything else of the wrong length or alphabet is refused. The
//! relay stores only a hash of the code and compares hashes in constant time; it hashes with its
//! own label, `SHA-384("patina-relay admin code v1\0" || canonical code)` in
//! `relay/src/codes.rs`, not with [`AdminCode::hash`]. The client sends the code itself (inside
//! the encrypted relay connection) and never needs a hash.

use zeroize::Zeroizing;

use super::types::Hash;
use crate::codec::value;
use crate::error::Result;
use crate::primitives::{ct_eq, random_array, sha384};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Characters of an admin code (without separators).
pub const ADMIN_CODE_CHARS: usize = 25;
const HASH_LABEL: &[u8] = b"patina-relay-admin-code-v1";

/// An admin code in its normalised form (25 upper-case characters), wiped when dropped.
#[derive(Clone)]
pub struct AdminCode(Zeroizing<String>);

impl PartialEq for AdminCode {
    fn eq(&self, other: &Self) -> bool {
        ct_eq(self.0.as_bytes(), other.0.as_bytes())
    }
}

impl Eq for AdminCode {}

impl std::fmt::Debug for AdminCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AdminCode(..)")
    }
}

impl AdminCode {
    /// A fresh code (125 bits of entropy).
    pub fn generate() -> Result<Self> {
        // 256 is a multiple of 32: each byte's low five bits are uniform.
        let bytes = random_array::<ADMIN_CODE_CHARS>()?;
        let mut s = Zeroizing::new(String::with_capacity(ADMIN_CODE_CHARS));
        for b in bytes.iter() {
            s.push(char::from(ALPHABET[usize::from(b & 31)]));
        }
        Ok(Self(s))
    }

    /// Parses a typed code: case-insensitive, spaces and hyphens ignored, exactly 25
    /// characters of the alphabet.
    pub fn parse(text: &str) -> Option<Self> {
        let mut s = Zeroizing::new(String::with_capacity(ADMIN_CODE_CHARS));
        for c in text.chars().filter(|c| *c != '-' && !c.is_whitespace()) {
            if s.len() == ADMIN_CODE_CHARS {
                return None;
            }
            s.push(char::from(ALPHABET[value(c)? as usize]));
        }
        (s.len() == ADMIN_CODE_CHARS).then_some(Self(s))
    }

    /// The canonical form only (25 upper-case characters of the alphabet, no separators):
    /// what travels in `wire::Request::Append`.
    pub fn from_canonical(text: &str) -> Option<Self> {
        let ok = text.len() == ADMIN_CODE_CHARS && text.bytes().all(|b| ALPHABET.contains(&b));
        ok.then(|| Self(Zeroizing::new(text.to_string())))
    }

    /// The canonical form.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The display form: five groups of five, separated by hyphens.
    pub fn display(&self) -> Zeroizing<String> {
        Zeroizing::new(crate::codec::group(&self.0, 5))
    }

    /// `SHA-384("patina-relay-admin-code-v1" || code)`: a hash for local use. It is not the
    /// relay's stored hash, which uses another label (see the module comment).
    pub fn hash(&self) -> Hash {
        let mut m = Zeroizing::new(HASH_LABEL.to_vec());
        m.extend_from_slice(self.0.as_bytes());
        sha384(&m)
    }

    /// Whether the code matches a stored hash (constant-time comparison).
    pub fn matches(&self, stored: &Hash) -> bool {
        ct_eq(&self.hash(), stored)
    }
}
