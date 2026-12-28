// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: minisign-compatible keys and signatures made in the test from a fixed Ed25519
//! seed, so signed plugins and repository lists need neither committed secret keys nor the
//! `minisign` program. The signatures use minisign's legacy algorithm (`Ed`: the data itself is
//! signed, not its BLAKE2b hash), which `updater::check_signature` accepts; the global signature
//! covers the signature and the trusted comment, as minisign makes it.

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};

use super::archive;

pub struct TestKey {
    pair: Ed25519KeyPair,
    id: [u8; 8],
}

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (at, shift) in [18u32, 12, 6, 0].into_iter().enumerate() {
            if at <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

impl TestKey {
    /// The key made from the seed `[seed; 32]`; its key id is `seed` repeated.
    pub fn new(seed: u8) -> TestKey {
        TestKey {
            pair: Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).expect("a 32-byte seed"),
            id: [seed; 8],
        }
    }

    /// The key line (line 2 of `minisign.pub`).
    pub fn key_line(&self) -> String {
        let mut bin = b"Ed".to_vec();
        bin.extend_from_slice(&self.id);
        bin.extend_from_slice(self.pair.public_key().as_ref());
        base64(&bin)
    }

    /// The text of a `minisign.pub` file.
    pub fn pub_file(&self) -> String {
        let id = format!("{:02X}", self.id[0]).repeat(self.id.len());
        format!(
            "untrusted comment: minisign public key {id}\n{}\n",
            self.key_line()
        )
    }

    /// A `.minisig` text for `data` with `trusted_comment`.
    pub fn sign(&self, data: &[u8], trusted_comment: &str) -> String {
        let signature = self.pair.sign(data);
        let mut bin = b"Ed".to_vec();
        bin.extend_from_slice(&self.id);
        bin.extend_from_slice(signature.as_ref());
        let global = self
            .pair
            .sign(&[signature.as_ref(), trusted_comment.as_bytes()].concat());
        format!(
            "untrusted comment: signature from minisign secret key\n{}\ntrusted comment: {trusted_comment}\n{}\n",
            base64(&bin),
            base64(global.as_ref())
        )
    }

    /// A plugin archive signed with this key as `examples/plugins/pack.sh` signs one.
    pub fn plugin(&self, manifest: &str, wasm: &[u8]) -> Vec<u8> {
        let manifest_sig = self.sign(manifest.as_bytes(), "patina-plugin manifest.toml");
        let wasm_sig = self.sign(wasm, &super::trust::binding(&manifest_sig));
        let public_key = self.pub_file();
        archive::write(&[
            (archive::MANIFEST, manifest.as_bytes()),
            (archive::WASM, wasm),
            (archive::PUBLIC_KEY, public_key.as_bytes()),
            (archive::MANIFEST_SIG, manifest_sig.as_bytes()),
            (archive::WASM_SIG, wasm_sig.as_bytes()),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        for (input, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), encoded);
        }
    }

    #[test]
    fn signatures_verify_like_minisign_ones() {
        let key = TestKey::new(7);
        assert!(minisign_verify::PublicKey::from_base64(&key.key_line()).is_ok());
        assert_eq!(
            super::super::trust::key_line(&key.pub_file()),
            Ok(key.key_line())
        );
        let sig = key.sign(b"data", "a comment");
        let checked = crate::updater::check_signature(&key.pub_file(), b"data", &sig).unwrap();
        assert_eq!(checked.trusted_comment(), "a comment");
        assert!(crate::updater::check_signature(&key.pub_file(), b"other", &sig).is_err());
        // Another key does not verify it.
        assert!(
            crate::updater::check_signature(&TestKey::new(8).pub_file(), b"data", &sig).is_err()
        );
        // The global signature covers the trusted comment.
        let changed = sig.replace("a comment", "b comment");
        assert!(crate::updater::check_signature(&key.pub_file(), b"data", &changed).is_err());
        // Signed plugins pass the plugin check with this key.
        let bytes = key.plugin(super::super::fixtures::MANIFEST, archive::WASM_MAGIC);
        let plugin = archive::parse(&bytes).unwrap();
        let verified = super::super::trust::verify(
            plugin.signature.as_ref().unwrap(),
            plugin.manifest.as_bytes(),
            &plugin.wasm,
        );
        assert_eq!(verified, Ok(key.key_line()));
    }
}
