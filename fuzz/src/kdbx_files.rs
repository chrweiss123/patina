// SPDX-License-Identifier: GPL-3.0-or-later
//! KeePass databases and key files (`secret_providers/kdbx/`), which come from anywhere: no
//! input panics, every limit holds, and only an authenticated file is ever decrypted.

use std::collections::HashSet;

use zeroize::Zeroizing;

use crate::modules::secrets::providers::kdbx::{self, header, kdf, keyfile, payload, xml};
use crate::modules::secrets::providers::MAX_ENTRIES;

/// The entry whose password the targets ask for (the test databases' `web01`).
const WANT: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x11];

/// What a parsed document promises.
fn check(document: &xml::Document) {
    assert!(document.entries.len() <= MAX_ENTRIES);
    let mut ids = HashSet::new();
    for entry in &document.entries {
        assert!(ids.insert(entry.uuid), "ids are unique");
        for field in [&entry.title, &entry.user, &entry.url] {
            assert!(field.len() <= xml::MAX_FIELD);
        }
        assert!(entry.group.len() <= kdbx::xml::MAX_PATH);
    }
    if let Some(Some(password)) = &document.password {
        assert!(password.len() <= xml::MAX_TEXT);
    }
}

fn xml_both_ways(xml_bytes: &[u8], stream: &payload::InnerStream) {
    for want in [None, Some(WANT)] {
        if let Ok(document) = xml::parse(xml_bytes, stream, want) {
            check(&document);
            if want.is_none() {
                assert!(document.password.is_none());
            }
        }
    }
}

/// Input: the first byte picks what the rest is:
///
/// * 0: a derived key (32 bytes) and a whole database file: the outer header, the KDF
///   parameters (checked, never run), then the header HMAC, the block stream, decryption, the
///   inner header and the XML with that key (the seeds carry the real key of a test file);
/// * 1: a key file's content;
/// * 2 / 3: a decrypted payload, plain or gzip: the inner header and the XML;
/// * 4: an XML document with a fixed inner stream;
/// * 5: a variant dictionary as KDF parameters.
pub fn kdbx(data: &[u8]) {
    let [mode, rest @ ..] = data else {
        return;
    };
    match mode % 6 {
        0 => {
            let Some((key, file)) = rest.split_first_chunk::<32>() else {
                return;
            };
            let Ok(parsed) = header::parse(file) else {
                return;
            };
            assert!(parsed.len <= file.len() && parsed.len <= header::MAX_HEADER);
            let _ = kdf::Kdf::from_params(&parsed.kdf);
            for want in [None, Some(WANT)] {
                let bytes = Zeroizing::new(file.to_vec());
                if let Ok(document) = kdbx::open_derived(bytes, &parsed, key, want) {
                    check(&document);
                }
            }
        }
        1 => {
            if rest.len() <= 1 << 20 {
                let _ = keyfile::key_of(rest);
            }
        }
        2 | 3 => {
            if let Ok(inner) = payload::inner(rest, mode % 6 == 3) {
                assert!(inner.xml.len() <= payload::MAX_XML);
                xml_both_ways(&inner.xml, &inner.stream);
            }
        }
        4 => xml_both_ways(rest, &payload::InnerStream::new(&[0x42; 64])),
        _ => {
            if let Ok(params) = header::dictionary(rest) {
                if let Ok(kdf::Kdf::Argon2 {
                    memory_kib,
                    iterations,
                    ..
                }) = kdf::Kdf::from_params(&params)
                {
                    assert!(u64::from(memory_kib) * 1024 <= kdf::MAX_ARGON2_MEMORY);
                    assert!(u64::from(memory_kib) * u64::from(iterations) <= kdf::MAX_ARGON2_WORK);
                }
            }
        }
    }
}
