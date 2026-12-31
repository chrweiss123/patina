// SPDX-License-Identifier: GPL-3.0-or-later
//! Known-answer tests: every primitive the format relies on, against published vectors (the
//! sources are named in kat_data.rs), through the same functions the vault calls. A library
//! update that changes one answer fails here before it can change a vault.

use argon2::{Algorithm, Argon2, Block, Params, Version};

use super::aead::{siv_decrypt, siv_encrypt, xchacha_decrypt, xchacha_encrypt};
use super::crypto::{hkdf_sha512, hmac_sha512, hmac_sha512_verify};
use super::kat_data::*;

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "even hex");
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

#[test]
fn hmac_sha512_matches_rfc_4231() {
    for (key, data, mac) in HMAC_SHA512 {
        let (key, data, mac) = (hex(key), hex(data), hex(mac));
        assert_eq!(hmac_sha512(&key, &[&data]).as_slice(), mac.as_slice());
        // In pieces, as the format feeds it.
        let (a, b) = data.split_at(data.len() / 2);
        assert_eq!(hmac_sha512(&key, &[a, b]).as_slice(), mac.as_slice());
        assert!(hmac_sha512_verify(&key, &[&data], &mac));
        let mut bad = mac.clone();
        bad[63] ^= 1;
        assert!(!hmac_sha512_verify(&key, &[&data], &bad));
        assert!(!hmac_sha512_verify(&key, &[&data], &mac[..63]));
    }
}

#[test]
fn hkdf_sha512_matches_the_wycheproof_vectors() {
    for (ikm, salt, info, okm) in HKDF_SHA512 {
        let (ikm, salt, info, okm) = (hex(ikm), hex(salt), hex(info), hex(okm));
        let mut out = vec![0u8; okm.len()];
        hkdf_sha512(&salt, &ikm, &[&info], &mut out);
        assert_eq!(out, okm);
        // The info in pieces gives the same bytes.
        let (a, b) = info.split_at(info.len() / 2);
        hkdf_sha512(&salt, &ikm, &[a, b], &mut out);
        assert_eq!(out, okm);
    }
}

#[test]
fn xchacha20_poly1305_matches_the_draft() {
    let (plaintext, aad, key, nonce, ciphertext, tag) = XCHACHA20_POLY1305;
    let (plaintext, aad) = (hex(plaintext), hex(aad));
    let key: [u8; 32] = hex(key).try_into().unwrap();
    let nonce: [u8; 24] = hex(nonce).try_into().unwrap();
    let mut expected = hex(ciphertext);
    expected.extend(hex(tag));
    let mut buf = plaintext.clone();
    buf.reserve(16);
    xchacha_encrypt(&key, &nonce, &aad, &mut buf).unwrap();
    assert_eq!(buf, expected);
    xchacha_decrypt(&key, &nonce, &aad, &mut buf).unwrap();
    assert_eq!(buf, plaintext);
    // A changed tag or associated data is refused.
    let mut bad = expected.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(xchacha_decrypt(&key, &nonce, &aad, &mut bad).is_err());
    let mut again = expected;
    assert!(xchacha_decrypt(&key, &nonce, b"other", &mut again).is_err());
}

#[test]
fn aes_256_gcm_siv_matches_rfc_8452() {
    for (plaintext, aad, key, nonce, result) in AES_256_GCM_SIV {
        let (plaintext, aad, result) = (hex(plaintext), hex(aad), hex(result));
        let key: [u8; 32] = hex(key).try_into().unwrap();
        let nonce: [u8; 12] = hex(nonce).try_into().unwrap();
        let mut buf = plaintext.clone();
        buf.reserve(16);
        siv_encrypt(&key, &nonce, &aad, &mut buf).unwrap();
        assert_eq!(buf, result);
        siv_decrypt(&key, &nonce, &aad, &mut buf).unwrap();
        assert_eq!(buf, plaintext);
        let mut bad = result.clone();
        bad[0] ^= 1;
        assert!(siv_decrypt(&key, &nonce, &aad, &mut bad).is_err());
    }
}

/// Argon2id as the format calls it (`argon2id_into`) against the reference implementation
/// (phc-winner-argon2, `echo -n password | argon2 somesalt -id -t 2 -m 16 -p 4 -l 24`).
#[test]
fn argon2id_matches_the_reference_implementation() {
    let mut out = [0u8; 24];
    super::kdf::argon2id_into(
        b"password",
        b"somesalt",
        super::kdf::KdfParams {
            mem_kib: 65_536,
            passes: 2,
            lanes: 4,
        },
        &mut out,
    )
    .unwrap();
    assert_eq!(
        out.to_vec(),
        hex("1758c6d82577fcdafec91b88b0f2b0d09f6be2cedc247054")
    );
}

/// RFC 9106, section 5.3 (Argon2id, version 0x13, with a secret and associated data, which the
/// format itself does not use): the crate computes the specified function.
#[test]
fn argon2id_matches_rfc_9106() {
    let params = argon2::ParamsBuilder::new()
        .m_cost(32)
        .t_cost(3)
        .p_cost(4)
        .data(argon2::AssociatedData::new(&[4u8; 12]).unwrap())
        .output_len(32)
        .build()
        .unwrap();
    let mut blocks = vec![Block::default(); params.block_count()];
    let argon =
        Argon2::new_with_secret(&[3u8; 8], Algorithm::Argon2id, Version::V0x13, params).unwrap();
    let mut out = [0u8; 32];
    argon
        .hash_password_into_with_memory(&[1u8; 32], &[2u8; 16], &mut out, &mut blocks)
        .unwrap();
    assert_eq!(
        out.to_vec(),
        hex("0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659")
    );
}
