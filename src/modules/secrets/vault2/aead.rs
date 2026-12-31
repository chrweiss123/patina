// SPDX-License-Identifier: GPL-3.0-or-later
//! Authenticated encryption with key commitment: the one way every wrapped key and every entry
//! of the format is sealed (see docs/vault-format.md, "Sealed blobs").
//!
//! A sealed blob is
//!
//! ```text
//! [32] salt           fresh from the kernel for every blob
//! [..] nonce(s)       24 bytes (XChaCha20-Poly1305), 12 (AES-256-GCM-SIV), 36 (cascade: 24, then 12)
//! u32  ciphertext length
//! ...  ciphertext     with the tag(s): +16 bytes, +16, +32 (cascade)
//! [64] commitment     HMAC-SHA-512 over aad, salt, nonce(s), length and ciphertext
//! ```
//!
//! The keys of one blob are made from the master key (the vault key or a lock's key) by HKDF-SHA-512
//! with the blob's own random salt and the info `vault id || blob id || purpose`: one key per
//! cipher layer and one for the commitment. So no (key, nonce) pair is ever used twice: a key is
//! used for one message only, and two blobs get the same key only if their 256-bit salts collide
//! (probability below 2^-177 for 2^40 blobs); the random nonce is a second, independent guard.
//!
//! The commitment is checked in constant time before any decryption. That makes the blob commit
//! to its key: no second key opens it (the "partitioning oracle" and invisible-salamander class
//! of attacks that plain AEADs allow), and a changed byte anywhere is refused before the cipher
//! sees it. Poly1305 and POLYVAL tags are checked as well by the ciphers themselves.

use aes_gcm_siv::{AeadInOut as _, Aes256GcmSiv, KeyInit as _};
use chacha20poly1305::aead::AeadInPlace as _;
use chacha20poly1305::{KeyInit as _, XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use super::crypto::{hkdf_sha512, hmac_sha512, hmac_sha512_verify, random, KEY_LEN, TAG_LEN};
use super::Error;

pub const SALT_LEN: usize = 32;
const XNONCE_LEN: usize = 24;
const SIV_NONCE_LEN: usize = 12;
const AEAD_TAG_LEN: usize = 16;
const INFO_PREFIX: &[u8] = b"patina vault v2\0";
const COMMIT_LABEL: &[u8] = b"patina vault v2 commitment\0";

/// The cipher of a vault (the byte in the preamble).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cipher {
    /// XChaCha20-Poly1305 (draft-irtf-cfrg-xchacha): the default.
    XChaCha20Poly1305,
    /// AES-256-GCM-SIV (RFC 8452).
    Aes256GcmSiv,
    /// XChaCha20-Poly1305 inside, AES-256-GCM-SIV outside, independent keys: stays secure while
    /// either one is.
    Cascade,
}

impl Cipher {
    pub const ALL: [Cipher; 3] = [
        Cipher::XChaCha20Poly1305,
        Cipher::Aes256GcmSiv,
        Cipher::Cascade,
    ];

    pub fn id(self) -> u8 {
        match self {
            Cipher::XChaCha20Poly1305 => 1,
            Cipher::Aes256GcmSiv => 2,
            Cipher::Cascade => 3,
        }
    }

    pub fn from_id(id: u8) -> Option<Cipher> {
        Cipher::ALL.into_iter().find(|cipher| cipher.id() == id)
    }

    fn nonce_len(self) -> usize {
        match self {
            Cipher::XChaCha20Poly1305 => XNONCE_LEN,
            Cipher::Aes256GcmSiv => SIV_NONCE_LEN,
            Cipher::Cascade => XNONCE_LEN + SIV_NONCE_LEN,
        }
    }

    fn tags_len(self) -> usize {
        match self {
            Cipher::Cascade => 2 * AEAD_TAG_LEN,
            _ => AEAD_TAG_LEN,
        }
    }

    /// The size of the sealed blob of `plaintext_len` bytes.
    pub fn sealed_len(self, plaintext_len: usize) -> usize {
        SALT_LEN + self.nonce_len() + 4 + plaintext_len + self.tags_len() + TAG_LEN
    }

    /// The plaintext size of a sealed blob of `sealed_len` bytes (`None`: too short).
    pub fn plaintext_len(self, sealed_len: usize) -> Option<usize> {
        sealed_len.checked_sub(self.sealed_len(0))
    }
}

/// What a blob is bound to besides its key: the vault, the blob (an entry or a lock) and what
/// it is for. All three go into the key derivation; `aad` goes into the ciphers and the
/// commitment.
pub struct Context<'a> {
    pub vault_id: &'a [u8; 16],
    pub id: &'a [u8; 16],
    pub aad: &'a [u8],
}

pub(super) fn subkey(
    master: &[u8],
    salt: &[u8],
    ctx: &Context<'_>,
    purpose: &[u8],
) -> Zeroizing<[u8; KEY_LEN]> {
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    hkdf_sha512(
        salt,
        master,
        &[INFO_PREFIX, ctx.vault_id, ctx.id, purpose],
        &mut *key,
    );
    key
}

fn xchacha(key: &[u8; KEY_LEN]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.into())
}

fn siv(key: &[u8; KEY_LEN]) -> Aes256GcmSiv {
    Aes256GcmSiv::new(key.into())
}

/// Encrypts `buf` in place (the tag is appended; `buf` must have the room reserved, so nothing
/// is copied to another place on the way).
pub fn xchacha_encrypt(
    key: &[u8; KEY_LEN],
    nonce: &[u8; XNONCE_LEN],
    aad: &[u8],
    buf: &mut Vec<u8>,
) -> Result<(), Error> {
    xchacha(key)
        .encrypt_in_place(XNonce::from_slice(nonce), aad, buf)
        .map_err(|_| Error::Crypto)
}

pub fn xchacha_decrypt(
    key: &[u8; KEY_LEN],
    nonce: &[u8; XNONCE_LEN],
    aad: &[u8],
    buf: &mut Vec<u8>,
) -> Result<(), Error> {
    xchacha(key)
        .decrypt_in_place(XNonce::from_slice(nonce), aad, buf)
        .map_err(|_| Error::Unlock)
}

pub fn siv_encrypt(
    key: &[u8; KEY_LEN],
    nonce: &[u8; SIV_NONCE_LEN],
    aad: &[u8],
    buf: &mut Vec<u8>,
) -> Result<(), Error> {
    siv(key)
        .encrypt_in_place(&(*nonce).into(), aad, buf)
        .map_err(|_| Error::Crypto)
}

pub fn siv_decrypt(
    key: &[u8; KEY_LEN],
    nonce: &[u8; SIV_NONCE_LEN],
    aad: &[u8],
    buf: &mut Vec<u8>,
) -> Result<(), Error> {
    siv(key)
        .decrypt_in_place(&(*nonce).into(), aad, buf)
        .map_err(|_| Error::Unlock)
}

/// The commitment over everything the blob consists of but the commitment.
fn commitment(
    key: &[u8],
    aad: &[u8],
    salt: &[u8],
    nonces: &[u8],
    ciphertext: &[u8],
) -> [u8; TAG_LEN] {
    hmac_sha512(
        key,
        &[
            COMMIT_LABEL,
            &(aad.len() as u64).to_be_bytes(),
            aad,
            salt,
            nonces,
            &(ciphertext.len() as u32).to_be_bytes(),
            ciphertext,
        ],
    )
}

/// Seals `plaintext` under `master` (see the module documentation).
pub fn seal(
    cipher: Cipher,
    master: &[u8],
    ctx: &Context<'_>,
    plaintext: &[u8],
) -> Result<Vec<u8>, Error> {
    let salt: [u8; SALT_LEN] = random()?;
    let nonces: [u8; XNONCE_LEN + SIV_NONCE_LEN] = random()?;
    let nonces = &nonces[..cipher.nonce_len()];
    // The cascade's nonces are the 24 bytes of the inner layer, then the 12 of the outer one.
    let (x_nonce, s_nonce) = match cipher {
        Cipher::XChaCha20Poly1305 => (Some(&nonces[..XNONCE_LEN]), None),
        Cipher::Aes256GcmSiv => (None, Some(&nonces[..SIV_NONCE_LEN])),
        Cipher::Cascade => (Some(&nonces[..XNONCE_LEN]), Some(&nonces[XNONCE_LEN..])),
    };
    let mut buf = Zeroizing::new(Vec::with_capacity(plaintext.len() + cipher.tags_len()));
    buf.extend_from_slice(plaintext);
    if let Some(nonce) = x_nonce {
        let purpose: &[u8] = if cipher == Cipher::Cascade {
            b"enc-inner"
        } else {
            b"enc"
        };
        let key = subkey(master, &salt, ctx, purpose);
        xchacha_encrypt(
            &key,
            nonce.try_into().map_err(|_| Error::Crypto)?,
            ctx.aad,
            &mut buf,
        )?;
    }
    if let Some(nonce) = s_nonce {
        let purpose: &[u8] = if cipher == Cipher::Cascade {
            b"enc-outer"
        } else {
            b"enc"
        };
        let key = subkey(master, &salt, ctx, purpose);
        siv_encrypt(
            &key,
            nonce.try_into().map_err(|_| Error::Crypto)?,
            ctx.aad,
            &mut buf,
        )?;
    }
    let commit_key = subkey(master, &salt, ctx, b"commit");
    let tag = commitment(&*commit_key, ctx.aad, &salt, nonces, &buf);
    let mut out = Vec::with_capacity(cipher.sealed_len(plaintext.len()));
    out.extend_from_slice(&salt);
    out.extend_from_slice(nonces);
    out.extend_from_slice(&(buf.len() as u32).to_be_bytes());
    out.extend_from_slice(&buf);
    out.extend_from_slice(&tag);
    Ok(out)
}

/// Opens a sealed blob: the commitment first (constant time), then the cipher layers. Every
/// failure is [`Error::Unlock`]: wrong key, changed bytes, wrong place.
pub fn open(
    cipher: Cipher,
    master: &[u8],
    ctx: &Context<'_>,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let nonce_len = cipher.nonce_len();
    let head = SALT_LEN + nonce_len;
    let minimum = cipher.sealed_len(0);
    if sealed.len() < minimum {
        return Err(Error::Unlock);
    }
    let salt = &sealed[..SALT_LEN];
    let nonces = &sealed[SALT_LEN..head];
    let len = u32::from_be_bytes(
        sealed[head..head + 4]
            .try_into()
            .map_err(|_| Error::Unlock)?,
    ) as usize;
    if head + 4 + len + TAG_LEN != sealed.len() || len < cipher.tags_len() {
        return Err(Error::Unlock);
    }
    let ciphertext = &sealed[head + 4..head + 4 + len];
    let tag = &sealed[head + 4 + len..];
    let commit_key = subkey(master, salt, ctx, b"commit");
    let parts: [&[u8]; 7] = [
        COMMIT_LABEL,
        &(ctx.aad.len() as u64).to_be_bytes(),
        ctx.aad,
        salt,
        nonces,
        &(len as u32).to_be_bytes(),
        ciphertext,
    ];
    if !hmac_sha512_verify(&*commit_key, &parts, tag) {
        return Err(Error::Unlock);
    }
    let mut buf = Zeroizing::new(Vec::with_capacity(ciphertext.len()));
    buf.extend_from_slice(ciphertext);
    if matches!(cipher, Cipher::Aes256GcmSiv | Cipher::Cascade) {
        let (purpose, nonce): (&[u8], &[u8]) = if cipher == Cipher::Cascade {
            (b"enc-outer", &nonces[XNONCE_LEN..])
        } else {
            (b"enc", nonces)
        };
        let key = subkey(master, salt, ctx, purpose);
        siv_decrypt(
            &key,
            nonce.try_into().map_err(|_| Error::Unlock)?,
            ctx.aad,
            &mut buf,
        )?;
    }
    if matches!(cipher, Cipher::XChaCha20Poly1305 | Cipher::Cascade) {
        let purpose: &[u8] = if cipher == Cipher::Cascade {
            b"enc-inner"
        } else {
            b"enc"
        };
        let key = subkey(master, salt, ctx, purpose);
        xchacha_decrypt(
            &key,
            nonces[..XNONCE_LEN].try_into().map_err(|_| Error::Unlock)?,
            ctx.aad,
            &mut buf,
        )?;
    }
    Ok(buf)
}
