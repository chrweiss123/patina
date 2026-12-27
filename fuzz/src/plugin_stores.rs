// SPDX-License-Identifier: GPL-3.0-or-later
//! The store file of a plugin's key-value store (`plugin-data/<name>/store.json`, plugin API 3):
//! the plugin writes what is in it, so it is not trusted on reading.

use crate::plugin::store::{self, Unreadable};

/// An accepted store file has only valid keys and reads back from what Patina writes to the
/// same entries; anything else is corrupt (set aside) or newer (left alone), never a panic.
pub fn plugin_store(data: &[u8]) {
    let entries = match store::parse(data) {
        Ok(entries) => entries,
        Err(Unreadable::Newer(version)) => {
            assert!(version > store::VERSION);
            return;
        }
        Err(Unreadable::Corrupt(_)) => return,
    };
    let mut used = 0;
    for key in entries.keys("") {
        assert!(store::check_key(key.as_bytes()).is_ok(), "{key:?}");
        used += store::cost(key, entries.get(key).unwrap());
    }
    assert_eq!(used, entries.used());
    let written = store::serialize(&entries);
    assert_eq!(store::parse(&written).as_ref(), Ok(&entries));
    assert_eq!(store::serialize(&store::parse(&written).unwrap()), written);
}
