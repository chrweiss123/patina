//! The symmetric state of the handshake, after the Noise Protocol Framework (revision 34,
//! section 5.2) with SHA-512 and HKDF-SHA-512: a chaining key `ck` that collects every shared
//! secret, a transcript hash `h` over every byte sent, and a cipher key `k` that encrypts with
//! `h` as associated data, so any change to an earlier byte breaks every later decryption.
//!
//! One deviation from Noise's `HKDF(ck, ikm)` with HMAC output blocks: the outputs are
//! HKDF-Expand with distinct labels (RFC 5869 as specified), which is the same construction
//! written with standard HKDF calls.

use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::primitives::{
    hkdf_64, hkdf_extract, hkdf_key, open, seal, sha512, sha512_parts, Key, HASH_LEN,
};

pub(crate) struct Symmetric {
    ck: Zeroizing<[u8; HASH_LEN]>,
    h: [u8; HASH_LEN],
    k: Option<Key>,
    n: u64,
}

impl Symmetric {
    pub(crate) fn new(protocol_name: &[u8]) -> Self {
        let h = sha512(protocol_name);
        Self {
            ck: Zeroizing::new(h),
            h,
            k: None,
            n: 0,
        }
    }

    pub(crate) fn mix_hash(&mut self, data: &[u8]) {
        self.h = sha512_parts(&[&self.h, data]);
    }

    pub(crate) fn mix_key(&mut self, ikm: &[u8]) {
        let prk = hkdf_extract(self.ck.as_ref(), ikm);
        self.ck = hkdf_64(prk.as_ref(), b"ck");
        self.k = Some(hkdf_key(prk.as_ref(), b"k"));
        self.n = 0;
    }

    pub(crate) fn mix_key_and_hash(&mut self, ikm: &[u8]) {
        let prk = hkdf_extract(self.ck.as_ref(), ikm);
        self.ck = hkdf_64(prk.as_ref(), b"ck");
        let th = hkdf_64(prk.as_ref(), b"h");
        self.mix_hash(th.as_ref());
        self.k = Some(hkdf_key(prk.as_ref(), b"k"));
        self.n = 0;
    }

    pub(crate) fn encrypt_and_hash(&mut self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let k = self.k.as_ref().ok_or(Error::State)?;
        let c = seal(k, self.n, &self.h, plaintext)?;
        self.n += 1;
        self.mix_hash(&c);
        Ok(c)
    }

    pub(crate) fn decrypt_and_hash(&mut self, ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let k = self.k.as_ref().ok_or(Error::State)?;
        let p = open(k, self.n, &self.h, ciphertext)?;
        self.n += 1;
        self.mix_hash(ciphertext);
        Ok(p)
    }

    pub(crate) fn hash(&self) -> [u8; HASH_LEN] {
        self.h
    }

    /// The final secret of the handshake (`Split` input): HKDF-Extract of the chaining key.
    pub(crate) fn split_root(&self) -> Zeroizing<[u8; HASH_LEN]> {
        hkdf_extract(self.ck.as_ref(), &self.h)
    }
}
