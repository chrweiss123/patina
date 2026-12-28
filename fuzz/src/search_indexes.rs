// SPDX-License-Identifier: GPL-3.0-or-later
//! The semantic search's index files (`index.jsonl`, then a `0xFF` byte, then `vectors.f32`):
//! reading never panics and stays within the limits; what is read writes back to the same
//! files and reads back the same; a search on it returns at most what was asked for, in order.
//! The checksum in the head would refuse nearly every changed input, so the same files are
//! read a second time with the checksum of the vectors put into the head.

use crate::search_index::{self, MAX_DIMS, MAX_ENTRIES, MAX_SOURCES};

fn check(meta: &[u8], vectors: &[u8]) {
    let Ok(index) = search_index::parse(meta, vectors) else {
        return;
    };
    assert!(index.len() <= MAX_ENTRIES && index.dims <= MAX_DIMS);
    assert!(index.sources.len() <= MAX_SOURCES);
    assert_eq!(index.vectors.len(), index.len() * index.dims);
    assert!(index.vectors.iter().all(|x| x.is_finite()));
    let (meta, bytes) = search_index::serialize(&index);
    assert_eq!(
        search_index::parse(meta.as_bytes(), &bytes),
        Ok(index.clone())
    );
    if index.dims > 0 {
        let query: Vec<f32> = (0..index.dims).map(|i| (i % 3) as f32 - 1.0).collect();
        let found = index.search(&query, 5);
        assert!(found.len() <= 5.min(index.len()));
        assert!(found.iter().all(|(at, _)| *at < index.len()));
        assert!(found
            .windows(2)
            .all(|pair| pair[0].1 >= pair[1].1 || pair[0].1.is_nan()));
    }
}

/// An index: its two files, split at the first `0xFF` (which UTF-8 never has).
pub fn search_index(data: &[u8]) {
    let (meta, vectors) = match data.iter().position(|b| *b == 0xFF) {
        Some(at) => (&data[..at], &data[at + 1..]),
        None => (data, &[][..]),
    };
    check(meta, vectors);
    // Again with the right checksum in the head.
    let Ok(text) = std::str::from_utf8(meta) else {
        return;
    };
    let (head, rest) = text.split_once('\n').unwrap_or((text, ""));
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(head) else {
        return;
    };
    if let Some(head) = value.as_object_mut() {
        head.insert(
            "sha256".into(),
            crate::plugin::repo::sha256_hex(vectors).into(),
        );
        check(format!("{value}\n{rest}").as_bytes(), vectors);
    }
}
