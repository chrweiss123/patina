// SPDX-License-Identifier: GPL-3.0-or-later
//! Timestamps in terminal text (`timestamp.rs`) and the TZif files of the time zone database
//! (`tzif.rs`).

use crate::timestamp as stamps;
use crate::tzif as zones;

/// The latest moment a timestamp can name: the end of the year 9999 (a day of slack).
const LATEST: u64 = 253_402_300_800 + 86_400;

/// Input: the first byte picks "now" and the local offset, the rest is text. Each line is a
/// terminal row: every Unix time found is a whole run of 10 or 13 digits (with a fraction)
/// inside the row that names a moment of 2001 to 2100; the timestamp under each column holds
/// that column, lies inside the row and parses on its own to the same moment, which is after
/// 1970 and before the year 10000 and writes as a date and time.
pub fn timestamp(data: &[u8]) {
    let [first, rest @ ..] = data else {
        return;
    };
    let now = [0, 1_000_000_000, 1_798_082_100, 4_102_444_799][usize::from(first & 3)];
    let offset = (i32::from(first >> 2) - 24) * 1800;
    let local = move |_: u64| offset;
    let text = String::from_utf8_lossy(rest);
    for line in text.lines().take(32) {
        let chars: Vec<char> = line.chars().take(512).collect();
        let mut end = 0;
        for range in stamps::find_epochs(&chars) {
            assert!(range.start >= end && range.end <= chars.len());
            end = range.end;
            let digits = chars[range.clone()]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            assert!(matches!(digits, 10 | 13), "{range:?}");
            let stamp = stamps::parse(&chars[range], now, &local).expect("an epoch parses");
            assert_eq!(stamp.zone, stamps::Zone::Epoch);
            assert!((1_000_000_000..4_102_444_800).contains(&stamp.unix));
        }
        for column in 0..chars.len().min(160) {
            let Some((range, stamp)) = stamps::at(&chars, column, now, &local) else {
                continue;
            };
            assert!(range.contains(&column) && range.end <= chars.len());
            assert_eq!(stamps::parse(&chars[range], now, &local), Some(stamp));
            assert!(stamp.unix < LATEST, "{stamp:?}");
            assert!(stamp.millis.is_none_or(|ms| ms < 1000));
            let written = crate::clock::fmt_date_time(stamp.unix, stamp.millis, offset);
            assert!(written.len() >= 19 && written.is_ascii(), "{written}");
        }
        if let Some(stamp) = stamps::parse(&chars, now, &local) {
            assert!(stamp.unix < LATEST, "{stamp:?}");
        }
    }
}

/// Input: a TZif file, or (not starting with `TZif`) the POSIX TZ rule of a minimal one. What
/// reads gives, at any time, an offset within 26 hours and a short printable abbreviation.
pub fn tzif(data: &[u8]) {
    let tz = if data.starts_with(b"TZif") {
        zones::parse(data)
    } else {
        zones::parse(&with_footer(data))
    };
    let Some(tz) = tz else {
        return;
    };
    for unix in [
        i64::MIN,
        -10_000_000_000,
        -1,
        0,
        1_000_000_000,
        1_798_082_100,
        4_102_444_799,
        100_000_000_000,
        i64::MAX,
    ] {
        let (offset, abbr) = tz.at(unix);
        assert!(offset.unsigned_abs() <= 26 * 3600, "{offset}");
        assert!(
            abbr.len() <= 6 && abbr.bytes().all(|b| b.is_ascii_graphic()),
            "{abbr:?}"
        );
    }
}

/// A version 2 TZif file with one type (UTC) and no transitions, then `footer`.
fn with_footer(footer: &[u8]) -> Vec<u8> {
    let header = || {
        let mut out = b"TZif2".to_vec();
        out.extend_from_slice(&[0; 15]);
        for count in [0u32, 0, 0, 0, 1, 4] {
            out.extend_from_slice(&count.to_be_bytes());
        }
        out
    };
    let kind = [0, 0, 0, 0, 0, 0, b'U', b'T', b'C', 0];
    let mut out = header();
    out.extend_from_slice(&kind);
    out.extend(header());
    out.extend_from_slice(&kind);
    out.push(b'\n');
    out.extend(footer.iter().copied().filter(|b| *b != b'\n'));
    out.push(b'\n');
    out
}
