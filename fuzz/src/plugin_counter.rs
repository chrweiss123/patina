// SPDX-License-Identifier: GPL-3.0-or-later
//! The number a plugin sends for a counter item of a bar (a whole number or a small JSON
//! object): untrusted text from a plugin.

use crate::plugin::counter;

/// Whatever the bytes are, a reading has a colour of the known set, the same text gives the
/// same reading, and a text over the limit gives none.
pub fn plugin_counter(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let first = counter::parse(text, "default");
    assert_eq!(first, counter::parse(text, "default"));
    if let Some(reading) = &first {
        assert!(counter::COLORS.contains(&reading.color));
        assert!(text.len() <= counter::MAX_LEN);
        // What is shown reads back as the same number.
        assert_eq!(
            counter::parse(&reading.value.to_string(), reading.color).as_ref(),
            Some(reading)
        );
    }
    if text.len() > counter::MAX_LEN {
        assert!(first.is_none());
    }
    // An item with several counters: a list that fits changes at most as many as there are,
    // and gives the same answer twice; what is refused changes nothing.
    let before = vec![
        counter::Reading {
            value: 1,
            color: "danger",
        };
        3
    ];
    let list = counter::parse_list(text, &before);
    assert_eq!(list, counter::parse_list(text, &before));
    if let Some(after) = &list {
        assert_eq!(after.len(), before.len());
        assert!(after.iter().all(|r| counter::COLORS.contains(&r.color)));
        assert!(text.len() <= counter::MAX_LEN * counter::MAX_COUNTERS);
    }
}
