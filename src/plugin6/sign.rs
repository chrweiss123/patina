// SPDX-License-Identifier: GPL-3.0-or-later
//! Signatures of packages and repository lists: the hybrid scheme of `patina-link` (Ed25519 and
//! ML-DSA-87, both must verify, bound as a composite signature), so a package signed today still
//! holds against a quantum computer and against a break of either algorithm alone.
//!
//! Keys and signatures are files of two lines: `patina-6 <kind>` and the bytes in lower-case hex.
//! A public key is identified by its **fingerprint**, the SHA-256 of its bytes in hex (64
//! characters). That is what is pinned for a repository, remembered for a plugin (trust on first
//! use) and listed in an index; the full key travels with the package or the repository and is
//! only used after its fingerprint matched.

pub use patina_link::sign::{Signature, SigningKey, VerifyingKey};

/// The context of the signature over a package's hash list.
pub const CONTEXT_PACKAGE: &[u8] = b"patina-plugin-6 package";
/// The context of the signature over a repository's `index.json`.
pub const CONTEXT_INDEX: &[u8] = b"patina-plugin-6 index";

/// The longest key or signature file that is read.
pub const MAX_PUBLIC_FILE: usize = 8 << 10;
pub const MAX_SIGNATURE_FILE: usize = 16 << 10;
pub const MAX_SECRET_FILE: usize = 1 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    PublicKey,
    SecretKey,
    Signature,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::PublicKey => "public-key",
            Kind::SecretKey => "secret-key",
            Kind::Signature => "signature",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignError {
    /// Not a file of this kind (first line wrong).
    WrongKind(Kind),
    /// Not hex, or not the right length.
    Malformed(Kind),
    /// The signature does not verify.
    Bad,
    Crypto(String),
}

impl std::fmt::Display for SignError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignError::WrongKind(k) => write!(
                f,
                "this is not a Patina {} file (its first line must be \"patina-6 {}\")",
                k.word(),
                k.word()
            ),
            SignError::Malformed(k) => {
                write!(f, "the {} file is damaged (not the expected hex)", k.word())
            }
            SignError::Bad => write!(
                f,
                "the signature does not match (the file was changed, or signed with another key)"
            ),
            SignError::Crypto(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SignError {}

const DIGITS: &[u8; 16] = b"0123456789abcdef";

pub fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 15)]));
    }
    out
}

/// Strict lower-case hex.
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    let b = text.as_bytes();
    if !b.len().is_multiple_of(2) {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    b.chunks(2)
        .map(|p| Some(digit(p[0])? << 4 | digit(p[1])?))
        .collect()
}

/// The text of a key or signature file.
pub fn armor(kind: Kind, bytes: &[u8]) -> String {
    format!("patina-6 {}\n{}\n", kind.word(), to_hex(bytes))
}

/// The bytes of a file made by [`armor`], exactly `len` of them.
pub fn dearmor(kind: Kind, text: &str, len: usize) -> Result<Vec<u8>, SignError> {
    let mut lines = text.lines();
    if lines.next() != Some(&format!("patina-6 {}", kind.word())) {
        return Err(SignError::WrongKind(kind));
    }
    let body = lines.next().ok_or(SignError::Malformed(kind))?;
    if lines.any(|l| !l.is_empty()) || body.len() != len * 2 {
        return Err(SignError::Malformed(kind));
    }
    from_hex(body).ok_or(SignError::Malformed(kind))
}

/// The fingerprint of a public key: 64 hex characters.
pub fn fingerprint(key: &VerifyingKey) -> String {
    crate::plugin::repo::sha256_hex(key.as_bytes())
}

/// Whether `text` is a fingerprint (64 lower-case hex characters).
pub fn fingerprint_ok(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A fingerprint in groups of four for people: `ab12 cd34 ...`.
pub fn fingerprint_spaced(fp: &str) -> String {
    fp.as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn public_file(key: &VerifyingKey) -> String {
    armor(Kind::PublicKey, key.as_bytes())
}

pub fn read_public(text: &str) -> Result<VerifyingKey, SignError> {
    let bytes = dearmor(Kind::PublicKey, text, patina_link::sign::HYBRID_PUBLIC_LEN)?;
    VerifyingKey::from_bytes(&bytes).map_err(|e| SignError::Crypto(e.to_string()))
}

pub fn secret_file(key: &SigningKey) -> String {
    armor(Kind::SecretKey, key.seed())
}

pub fn read_secret(text: &str) -> Result<SigningKey, SignError> {
    let bytes = dearmor(Kind::SecretKey, text, patina_link::sign::HYBRID_SEED_LEN)?;
    let seed: [u8; patina_link::sign::HYBRID_SEED_LEN] = bytes
        .try_into()
        .map_err(|_| SignError::Malformed(Kind::SecretKey))?;
    Ok(SigningKey::from_seed(&seed))
}

pub fn signature_file(sig: &Signature) -> String {
    armor(Kind::Signature, sig.as_bytes())
}

pub fn read_signature(text: &str) -> Result<Signature, SignError> {
    let bytes = dearmor(Kind::Signature, text, patina_link::sign::HYBRID_SIG_LEN)?;
    Signature::from_bytes(&bytes).map_err(|e| SignError::Crypto(e.to_string()))
}

pub fn sign(key: &SigningKey, context: &[u8], message: &[u8]) -> Result<String, SignError> {
    key.sign(context, message)
        .map(|s| signature_file(&s))
        .map_err(|e| SignError::Crypto(e.to_string()))
}

/// Checks `signature_text` over `message` with the key of `public_text`; returns the key's
/// fingerprint.
pub fn verify(
    public_text: &str,
    signature_text: &str,
    context: &[u8],
    message: &[u8],
) -> Result<String, SignError> {
    let key = read_public(public_text)?;
    let sig = read_signature(signature_text)?;
    key.verify(context, message, &sig)
        .map_err(|_| SignError::Bad)?;
    Ok(fingerprint(&key))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One key for the tests of this file (generating is cheap, signing a few milliseconds).
    #[test]
    fn sign_and_verify_round_trip_and_tamper() {
        let key = SigningKey::generate().unwrap();
        let public = public_file(&key.verifying_key());
        let sig = sign(&key, CONTEXT_PACKAGE, b"hashes").unwrap();
        let fp = verify(&public, &sig, CONTEXT_PACKAGE, b"hashes").unwrap();
        assert!(fingerprint_ok(&fp));
        assert_eq!(fp, fingerprint(&key.verifying_key()));
        // Another message, another context, another key, a flipped bit in either half.
        assert_eq!(
            verify(&public, &sig, CONTEXT_PACKAGE, b"other"),
            Err(SignError::Bad)
        );
        assert_eq!(
            verify(&public, &sig, CONTEXT_INDEX, b"hashes"),
            Err(SignError::Bad)
        );
        let other = public_file(&SigningKey::generate().unwrap().verifying_key());
        assert_eq!(
            verify(&other, &sig, CONTEXT_PACKAGE, b"hashes"),
            Err(SignError::Bad)
        );
        let raw = dearmor(Kind::Signature, &sig, patina_link::sign::HYBRID_SIG_LEN).unwrap();
        for at in [0, 63, 64, 4000] {
            let mut bad = raw.clone();
            bad[at] ^= 1;
            let text = armor(Kind::Signature, &bad);
            assert_eq!(
                verify(&public, &text, CONTEXT_PACKAGE, b"hashes"),
                Err(SignError::Bad),
                "{at}"
            );
        }
    }

    #[test]
    fn key_files_round_trip_and_refuse_damage() {
        let key = SigningKey::generate().unwrap();
        let secret = secret_file(&key);
        assert_eq!(read_secret(&secret).unwrap().seed(), key.seed());
        assert_eq!(
            read_public(&public_file(&key.verifying_key())).unwrap(),
            key.verifying_key()
        );
        assert!(matches!(
            read_secret("patina-6 public-key\n00\n"),
            Err(SignError::WrongKind(Kind::SecretKey))
        ));
        let short = format!("patina-6 secret-key\n{}\n", "00".repeat(63));
        assert!(matches!(
            read_secret(&short),
            Err(SignError::Malformed(Kind::SecretKey))
        ));
        let extra = format!("{secret}more\n");
        assert!(matches!(read_secret(&extra), Err(SignError::Malformed(_))));
    }

    #[test]
    fn hex_is_strict() {
        assert_eq!(from_hex("00ff"), Some(vec![0, 255]));
        for bad in ["0", "0G", "00FF", "0 0", "é0"] {
            assert_eq!(from_hex(bad), None, "{bad}");
        }
        assert!(!fingerprint_ok(&"A".repeat(64)));
        assert!(!fingerprint_ok("abc"));
        assert_eq!(fingerprint_spaced("abcdefgh"), "abcd efgh");
    }
}
