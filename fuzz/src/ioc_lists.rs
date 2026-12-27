// SPDX-License-Identifier: GPL-3.0-or-later
//! IOC lists of log highlighting (`loghl/ioc.rs`) and the detectors (`loghl/detect.rs`).
//!
//! Input: the first byte picks the format (bit 0: CSV, else text) and the room for entries
//! (the other bits), the rest is the file. Every entry kept is within the length limits and
//! holds no white space, control or hidden character; the room is never exceeded. Then each
//! line of the file is a row of terminal text: the IOC matches and the detectors' matches
//! are ordered, without overlaps and inside the row, IPv6 matches read as addresses and
//! hashes are hex words of the three lengths.

use crate::cleantext::is_hidden;
use crate::loghl::detect::{self, Kind};
use crate::loghl::ioc::{self, IocSet};

pub fn ioc_list(data: &[u8]) {
    let [first, rest @ ..] = data else {
        return;
    };
    let csv = first & 1 == 1;
    let room = usize::from(first >> 1);
    let text = String::from_utf8_lossy(rest);
    let parsed = ioc::parse(&text, csv, room);
    assert!(parsed.entries.len() <= room, "more entries than room");
    assert!(!parsed.cut || parsed.entries.len() == room);
    for entry in &parsed.entries {
        let len = entry.chars().count();
        assert!(
            (ioc::MIN_ENTRY_CHARS..=ioc::MAX_LINE_CHARS * 2).contains(&len),
            "entry length {len}: {entry:?}"
        );
        assert!(
            !entry.chars().any(|c| c.is_whitespace() || is_hidden(c)),
            "unclean entry {entry:?}"
        );
    }
    let set = IocSet::new(parsed.entries);
    for line in text.lines().take(64) {
        let chars: Vec<char> = line.chars().take(1024).collect();
        let found = detect::find(&chars);
        let mut end = 0;
        for f in &found {
            assert!(f.range.start >= end && f.range.start < f.range.end);
            assert!(f.range.end <= chars.len());
            end = f.range.end;
            let text: String = chars[f.range.clone()].iter().collect();
            match f.kind {
                Kind::Hash => assert!(
                    matches!(text.len(), 32 | 40 | 64)
                        && text.chars().all(|c| c.is_ascii_hexdigit()),
                    "hash {text:?}"
                ),
                Kind::Ip if text.contains(':') => {
                    assert!(text.parse::<std::net::Ipv6Addr>().is_ok(), "IPv6 {text:?}")
                }
                _ => {}
            }
        }
        let mut end = 0;
        for range in set.find(&chars, &found) {
            assert!(range.start >= end && range.start < range.end && range.end <= chars.len());
            end = range.end;
        }
    }
}
