//! Thin wrappers around the primitives, so every other module uses the same few functions:
//! the operating system's random numbers, SHA-512, SHA3-256, HKDF-SHA-512 (RFC 5869) and
//! ChaCha20-Poly1305 (RFC 8439) with 256-bit keys. Hashes, HKDF and the AEAD are the formally
//! verified HACL* code of libcrux.

use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::error::{Error, Result};

/// Length of the AEAD key (ChaCha20-Poly1305, 256 bit).
pub const KEY_LEN: usize = 32;
/// Length of the AEAD tag.
pub const TAG_LEN: usize = 16;
/// Length of SHA-512 / HKDF-SHA-512 outputs.
pub const HASH_LEN: usize = 64;

/// A 256-bit symmetric key, wiped when dropped.
pub(crate) type Key = Zeroizing<[u8; KEY_LEN]>;

/// Fills `buf` from the operating system's random number generator (getrandom(2)).
pub(crate) fn random(buf: &mut [u8]) -> Result<()> {
    getrandom::getrandom(buf).map_err(|_| Error::Rng)
}

/// A fresh random array.
pub(crate) fn random_array<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut out = Zeroizing::new([0u8; N]);
    random(out.as_mut())?;
    Ok(out)
}

/// SHA-512 (FIPS 180-4).
pub(crate) fn sha512(data: &[u8]) -> [u8; HASH_LEN] {
    libcrux_sha2::sha512(data)
}

/// SHA-512 over several parts, as if concatenated.
pub(crate) fn sha512_parts(parts: &[&[u8]]) -> [u8; HASH_LEN] {
    sha512(&parts.concat())
}

/// SHA-384 (FIPS 180-4): hashes of the team log and of admin codes.
pub(crate) fn sha384(data: &[u8]) -> [u8; 48] {
    libcrux_sha2::sha384(data)
}

/// SHA3-256 (FIPS 202).
pub(crate) fn sha3_256(data: &[u8]) -> [u8; 32] {
    libcrux_sha3::sha256(data)
}

/// SHAKE256 (FIPS 202) with an output of `N` bytes.
pub(crate) fn shake256<const N: usize>(data: &[u8]) -> [u8; N] {
    libcrux_sha3::shake256::<N>(data)
}

/// HKDF-Extract with SHA-512 (RFC 5869, section 2.2).
pub(crate) fn hkdf_extract(salt: &[u8], ikm: &[u8]) -> Zeroizing<[u8; HASH_LEN]> {
    let mut prk = Zeroizing::new([0u8; HASH_LEN]);
    // Cannot fail: the output buffer has exactly the hash length.
    let _ = libcrux_hkdf::extract(libcrux_hkdf::Algorithm::Sha512, prk.as_mut(), salt, ikm);
    prk
}

/// HKDF-Expand with SHA-512 (RFC 5869, section 2.3) into `out` (at most 255 * 64 bytes).
pub(crate) fn hkdf_expand(prk: &[u8], info: &[u8], out: &mut [u8]) {
    // Our outputs are at most 64 bytes and the PRK always 64 bytes: this cannot fail.
    let _ = libcrux_hkdf::expand(libcrux_hkdf::Algorithm::Sha512, out, prk, info);
}

/// HKDF-Expand into a 256-bit key.
pub(crate) fn hkdf_key(prk: &[u8], info: &[u8]) -> Key {
    let mut k = Zeroizing::new([0u8; KEY_LEN]);
    hkdf_expand(prk, info, k.as_mut());
    k
}

/// HKDF-Expand into a 512-bit value (a new chaining key or root).
pub(crate) fn hkdf_64(prk: &[u8], info: &[u8]) -> Zeroizing<[u8; HASH_LEN]> {
    let mut k = Zeroizing::new([0u8; HASH_LEN]);
    hkdf_expand(prk, info, k.as_mut());
    k
}

/// The 96-bit AEAD nonce of a 64-bit counter: four zero bytes, then the counter big-endian
/// (as in the Noise framework's ChaChaPoly cipher, but big-endian like the rest of the wire).
fn nonce(counter: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&counter.to_be_bytes());
    n
}

/// ChaCha20-Poly1305 encryption: returns ciphertext || tag.
pub(crate) fn seal(
    key: &[u8; KEY_LEN],
    counter: u64,
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let mut out = vec![0u8; plaintext.len() + TAG_LEN];
    libcrux_chacha20poly1305::encrypt(key, plaintext, &mut out, aad, &nonce(counter))
        .map_err(|_| Error::TooLarge)?;
    Ok(out)
}

/// ChaCha20-Poly1305 decryption of ciphertext || tag; the plaintext is wiped when dropped.
pub(crate) fn open(
    key: &[u8; KEY_LEN],
    counter: u64,
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    if ciphertext.len() < TAG_LEN {
        return Err(Error::Decrypt);
    }
    let mut out = Zeroizing::new(vec![0u8; ciphertext.len() - TAG_LEN]);
    libcrux_chacha20poly1305::decrypt(key, out.as_mut_slice(), ciphertext, aad, &nonce(counter))
        .map_err(|_| Error::Decrypt)?;
    Ok(out)
}

/// Length of an XChaCha20-Poly1305 nonce.
pub(crate) const XNONCE_LEN: usize = 24;

/// XChaCha20-Poly1305 (draft-arciszewski-xchacha-03) with a fresh random 192-bit nonce:
/// returns nonce || ciphertext || tag. Random nonces of this length never repeat in practice.
pub(crate) fn xseal(key: &[u8; KEY_LEN], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let nonce = random_array::<XNONCE_LEN>()?;
    let mut out = vec![0u8; XNONCE_LEN + plaintext.len() + TAG_LEN];
    out[..XNONCE_LEN].copy_from_slice(nonce.as_ref());
    libcrux_chacha20poly1305::xchacha20_poly1305::encrypt(
        key,
        plaintext,
        &mut out[XNONCE_LEN..],
        aad,
        &nonce,
    )
    .map_err(|_| Error::TooLarge)?;
    Ok(out)
}

/// Opens [`xseal`]'s nonce || ciphertext || tag; the plaintext is wiped when dropped.
pub(crate) fn xopen(key: &[u8; KEY_LEN], aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if sealed.len() < XNONCE_LEN + TAG_LEN {
        return Err(Error::Decrypt);
    }
    let (nonce, ciphertext) = sealed.split_at(XNONCE_LEN);
    let mut n = [0u8; XNONCE_LEN];
    n.copy_from_slice(nonce);
    let mut out = Zeroizing::new(vec![0u8; ciphertext.len() - TAG_LEN]);
    libcrux_chacha20poly1305::xchacha20_poly1305::decrypt(
        key,
        out.as_mut_slice(),
        ciphertext,
        aad,
        &n,
    )
    .map_err(|_| Error::Decrypt)?;
    Ok(out)
}

/// Constant-time equality of two byte strings (lengths are public).
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

// Public aliases for the known-answer tests (`patina_link::kat`).
#[doc(hidden)]
pub fn sha512_pub(data: &[u8]) -> [u8; HASH_LEN] {
    sha512(data)
}
#[doc(hidden)]
pub fn sha3_256_pub(data: &[u8]) -> [u8; 32] {
    sha3_256(data)
}
#[doc(hidden)]
pub fn hkdf_extract_pub(salt: &[u8], ikm: &[u8]) -> Vec<u8> {
    hkdf_extract(salt, ikm).to_vec()
}
#[doc(hidden)]
pub fn hkdf_expand_pub(prk: &[u8], info: &[u8], out: &mut [u8]) {
    hkdf_expand(prk, info, out)
}
#[doc(hidden)]
pub fn seal_pub(
    key: &[u8; KEY_LEN],
    nonce: &[u8; 12],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let mut out = vec![0u8; plaintext.len() + TAG_LEN];
    libcrux_chacha20poly1305::encrypt(key, plaintext, &mut out, aad, nonce)
        .map_err(|_| Error::TooLarge)?;
    Ok(out)
}
#[doc(hidden)]
pub fn open_pub(
    key: &[u8; KEY_LEN],
    nonce: &[u8; 12],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>> {
    if ciphertext.len() < TAG_LEN {
        return Err(Error::Decrypt);
    }
    let mut out = vec![0u8; ciphertext.len() - TAG_LEN];
    libcrux_chacha20poly1305::decrypt(key, &mut out, ciphertext, aad, nonce)
        .map_err(|_| Error::Decrypt)?;
    Ok(out)
}
