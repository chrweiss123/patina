// SPDX-License-Identifier: GPL-3.0-or-later
//! Timestamps in terminal text and the moment they name, for the hover that shows a timestamp
//! in UTC and in local time.
//!
//! Found: the forms log highlighting colours (`loghl::detect::find_timestamps`: ISO 8601 /
//! RFC 3339, syslog, the common log format) when they have a date and a time, and Unix times
//! of 10 digits (seconds, optionally with a fraction) or 13 digits (milliseconds) between 2001
//! and 2100 as whole words, so most plain numbers are no timestamp. Only the row under the
//! pointer is looked at, once per cell the pointer moves to.
//!
//! A time without a zone (syslog, ISO without `Z` or offset) is taken as local time of this
//! computer and marked as assumed; syslog has no year either: the current one, or the year
//! before when that would put the time more than a day into the future (a day of slack for
//! hosts in zones ahead of this one).
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::ops::Range;

use crate::clock::{civil_at, month_days, unix_from_civil};

/// Unix seconds of the first and the last moment a bare number counts as a time (2001-09-09,
/// the first 10-digit second, to 2100-01-01).
const EPOCH_RANGE: Range<u64> = 1_000_000_000..4_102_444_800;

/// A moment found in text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// Unix seconds.
    pub unix: u64,
    /// Milliseconds, when the text had a fraction.
    pub millis: Option<u16>,
    /// What the text said about the zone.
    pub zone: Zone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    /// An offset or `Z` was given.
    Given,
    /// None was given: local time of this computer assumed.
    Assumed,
    /// A Unix time (always UTC).
    Epoch,
}

/// The timestamp at `column` of a row (one `char` per cell) and its range, if there is one.
/// `now` is the time now (Unix seconds) and `local` the local offset at a time.
pub fn at(
    chars: &[char],
    column: usize,
    now: u64,
    local: &dyn Fn(u64) -> i32,
) -> Option<(Range<usize>, Stamp)> {
    crate::loghl::detect::find_timestamps(chars)
        .into_iter()
        .chain(find_epochs(chars))
        .find(|range| range.contains(&column))
        .and_then(|range| Some((range.clone(), parse(&chars[range], now, local)?)))
}

/// Unix times as whole words: 10 digits with an optional fraction (`1700000000.123`), or 13
/// digits, in [`EPOCH_RANGE`]. Not after `.`, `,`, `-` or `+` (a version, a decimal, a range,
/// a sign) and not followed by `.` and a digit.
pub fn find_epochs(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let run = chars[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if run == 0 {
            i += 1;
            continue;
        }
        let start = i;
        i += run;
        let before = start.checked_sub(1).map(|at| chars[at]);
        if before.is_some_and(|c| c.is_alphanumeric() || "_.,-+".contains(c)) {
            continue;
        }
        let mut end = i;
        let fraction = match (chars.get(end), run) {
            (Some('.'), 10) => chars[end + 1..]
                .iter()
                .take(10)
                .take_while(|c| c.is_ascii_digit())
                .count(),
            _ => 0,
        };
        if (1..=9).contains(&fraction) {
            end += 1 + fraction;
        }
        let after = chars.get(end);
        let after_ok = after.is_none_or(|c| !(c.is_alphanumeric() || *c == '_'))
            && !(after == Some(&'.') && chars.get(end + 1).is_some_and(char::is_ascii_digit));
        if after_ok && epoch(&chars[start..end]).is_some() {
            found.push(start..end);
            i = end;
        }
    }
    found
}

/// A cursor over the characters of one timestamp.
struct Cursor<'a> {
    chars: &'a [char],
    at: usize,
}

impl Cursor<'_> {
    fn eat(&mut self, c: char) -> bool {
        let ok = self.chars.get(self.at) == Some(&c);
        self.at += usize::from(ok);
        ok
    }

    /// Exactly `count` digits.
    fn digits(&mut self, count: usize) -> Option<u64> {
        let part = self.chars.get(self.at..self.at + count)?;
        let mut value = 0;
        for c in part {
            value = value * 10 + u64::from(c.to_digit(10)?);
        }
        self.at += count;
        Some(value)
    }

    /// `.123` or `,123` (1 to 9 digits), as milliseconds.
    fn fraction(&mut self) -> Option<u16> {
        if !matches!(self.chars.get(self.at), Some('.' | ',')) {
            return None;
        }
        let digits = self.chars[self.at + 1..]
            .iter()
            .take(10)
            .take_while(|c| c.is_ascii_digit())
            .count();
        if !(1..=9).contains(&digits) {
            return None;
        }
        // Fewer than three digits are padded with zeros: `.5` is 500 ms.
        let millis = (0..3).fold(0, |millis, index| {
            let digit = match self.chars[self.at + 1..].get(index) {
                Some(c) if index < digits => c.to_digit(10).unwrap_or(0) as u16,
                _ => 0,
            };
            millis * 10 + digit
        });
        self.at += 1 + digits;
        Some(millis)
    }

    /// `hh:mm[:ss]` (seconds required with `seconds`), as seconds of the day.
    fn time(&mut self, seconds: bool) -> Option<u64> {
        let hour = self.digits(2).filter(|h| *h <= 23)?;
        self.eat(':').then_some(())?;
        let minute = self.digits(2).filter(|m| *m <= 59)?;
        let second = if self.eat(':') {
            // A leap second counts as the last second of its minute.
            self.digits(2).filter(|s| *s <= 60)?.min(59)
        } else if seconds {
            return None;
        } else {
            0
        };
        Some(hour * 3600 + minute * 60 + second)
    }

    /// `Z`, `+hh`, `+hhmm` or `+hh:mm` (also `-`), in seconds east.
    fn zone(&mut self) -> Option<i64> {
        let start = self.at;
        let zone = self.zone_inner();
        if zone.is_none() {
            self.at = start;
        }
        zone
    }

    fn zone_inner(&mut self) -> Option<i64> {
        if self.eat('Z') {
            return Some(0);
        }
        let sign = match self.chars.get(self.at) {
            Some('+') => 1,
            Some('-') => -1,
            _ => return None,
        };
        self.at += 1;
        let hours = self.digits(2).filter(|h| *h <= 14)?;
        let colon = self.eat(':');
        let minutes = match self.digits(2) {
            Some(m) if m <= 59 => m,
            Some(_) => return None,
            None if colon => return None,
            None => 0,
        };
        Some(sign * (hours * 3600 + minutes * 60) as i64)
    }

    fn done(&self) -> bool {
        self.at == self.chars.len()
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A month abbreviation at the cursor, 1 to 12.
fn month(cursor: &mut Cursor) -> Option<u64> {
    let part = cursor.chars.get(cursor.at..cursor.at + 3)?;
    let index = MONTHS
        .iter()
        .position(|m| m.chars().eq(part.iter().copied()))?;
    cursor.at += 3;
    Some(index as u64 + 1)
}

/// Unix seconds of a date and seconds of the day, the date checked.
fn civil_secs(year: u64, month: u64, day: u64, secs: u64) -> Option<i64> {
    if !(1..=month_days(year, month)).contains(&day) {
        return None;
    }
    Some(unix_from_civil(year, month, day, 0, 0, 0)? as i64 + secs as i64)
}

/// A local wall-clock time (seconds as if it were UTC) as Unix seconds.
fn from_local(wall: i64, local: &dyn Fn(u64) -> i32) -> i64 {
    let offset = |at: i64| i64::from(local(at.max(0) as u64));
    // The offset at the moment itself, found from a first guess (right except within the hour
    // a clock change makes ambiguous).
    wall - offset(wall - offset(wall))
}

/// The moment `chars` (one whole timestamp) names; `None` for anything else, a date or a time
/// alone, or a moment before 1970.
pub fn parse(chars: &[char], now: u64, local: &dyn Fn(u64) -> i32) -> Option<Stamp> {
    let mut cursor = Cursor { chars, at: 0 };
    let (unix, millis, zone) = if let Some(stamp) = epoch(chars) {
        return Some(stamp);
    } else if chars.get(4) == Some(&'-') {
        // ISO 8601: 2024-05-01T10:20:30.123+02:00
        let year = cursor.digits(4)?;
        cursor.eat('-').then_some(())?;
        let month = cursor.digits(2)?;
        cursor.eat('-').then_some(())?;
        let day = cursor.digits(2)?;
        (cursor.eat('T') || cursor.eat(' ')).then_some(())?;
        let secs = cursor.time(false)?;
        let millis = cursor.fraction();
        let wall = civil_secs(year, month, day, secs)?;
        // The zone may follow after a space (`ls --full-time`, `stat`, git).
        let zone = cursor
            .zone()
            .or_else(|| cursor.eat(' ').then(|| cursor.zone()).flatten());
        match zone {
            Some(offset) => (wall - offset, millis, Zone::Given),
            None => (from_local(wall, local), millis, Zone::Assumed),
        }
    } else if chars.get(2) == Some(&'/') {
        // Common log format: 10/Oct/2024:13:55:36 +0200
        let day = cursor.digits(2)?;
        cursor.eat('/').then_some(())?;
        let month = month(&mut cursor)?;
        cursor.eat('/').then_some(())?;
        let year = cursor.digits(4)?;
        cursor.eat(':').then_some(())?;
        let secs = cursor.time(true)?;
        let millis = cursor.fraction();
        let wall = civil_secs(year, month, day, secs)?;
        match cursor.eat(' ').then(|| cursor.zone()).flatten() {
            Some(offset) => (wall - offset, millis, Zone::Given),
            None => (from_local(wall, local), millis, Zone::Assumed),
        }
    } else {
        // Syslog: May  1 10:20:30 (no year, no zone).
        let month = month(&mut cursor)?;
        cursor.eat(' ').then_some(())?;
        cursor.eat(' ');
        let day = cursor.digits(2).or_else(|| cursor.digits(1))?;
        cursor.eat(' ').then_some(())?;
        let secs = cursor.time(true)?;
        let millis = cursor.fraction();
        let this_year = civil_at(now, local(now)).0;
        let latest = i64::try_from(now)
            .unwrap_or(i64::MAX)
            .saturating_add(86_400);
        // February 29 of a year without one is of the year before too.
        let unix = match civil_secs(this_year, month, day, secs) {
            Some(wall) if from_local(wall, local) <= latest => from_local(wall, local),
            _ => from_local(civil_secs(this_year - 1, month, day, secs)?, local),
        };
        (unix, millis, Zone::Assumed)
    };
    if !cursor.done() {
        return None;
    }
    Some(Stamp {
        unix: u64::try_from(unix).ok()?,
        millis,
        zone,
    })
}

/// A Unix time: 10 digits with an optional fraction, or 13 digits, in [`EPOCH_RANGE`].
fn epoch(chars: &[char]) -> Option<Stamp> {
    let run = chars.iter().take_while(|c| c.is_ascii_digit()).count();
    if !matches!(run, 10 | 13) {
        return None;
    }
    let mut cursor = Cursor { chars, at: 0 };
    let value = cursor.digits(run)?;
    let (unix, millis) = match run {
        10 => (value, cursor.fraction()),
        13 => (value / 1000, Some((value % 1000) as u16)),
        _ => return None,
    };
    (cursor.done() && EPOCH_RANGE.contains(&unix)).then_some(Stamp {
        unix,
        millis,
        zone: Zone::Epoch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    /// Parsed with "now" at 2026-12-24 03:15 UTC and a local zone of UTC+1.
    fn parsed(text: &str) -> Option<Stamp> {
        parse(&chars(text), NOW, &|_| 3600)
    }

    const NOW: u64 = 1_798_082_100;

    fn unix(year: u64, month: u64, day: u64, h: u64, m: u64, s: u64) -> u64 {
        unix_from_civil(year, month, day, h, m, s).unwrap()
    }

    #[test]
    fn iso_times_with_and_without_a_zone() {
        let given = |unix, millis| {
            Some(Stamp {
                unix,
                millis,
                zone: Zone::Given,
            })
        };
        let t = unix(2024, 5, 1, 8, 20, 30);
        assert_eq!(parsed("2024-05-01T08:20:30Z"), given(t, None));
        assert_eq!(
            parsed("2024-05-01T10:20:30.123456+02:00"),
            given(t, Some(123))
        );
        assert_eq!(parsed("2024-05-01T10:20:30,5+0200"), given(t, Some(500)));
        assert_eq!(parsed("2024-05-01 05:20:30-03"), given(t, None));
        assert_eq!(parsed("2024-05-01T08:20Z"), given(t - 30, None));
        // A space before the zone, as `ls --full-time`, `stat` and git write it.
        assert_eq!(parsed("2024-05-01 10:20:30.5 +0200"), given(t, Some(500)));
        let row = chars("Modify: 2024-05-01 10:20:30 +0200");
        let (range, stamp) = at(&row, 10, NOW, &|_| 3600).unwrap();
        assert_eq!((range, stamp), (8..33, given(t, None).unwrap()));
        // No zone: local (UTC+1 here) assumed.
        let assumed = parsed("2024-05-01 09:20:30").unwrap();
        assert_eq!((assumed.unix, assumed.zone), (t, Zone::Assumed));
        // A leap second is the last second of its minute.
        assert_eq!(
            parsed("2016-12-31T23:59:60Z").unwrap().unix,
            unix(2016, 12, 31, 23, 59, 59)
        );
    }

    #[test]
    fn web_server_and_syslog_times() {
        let t = unix(2024, 10, 10, 11, 55, 36);
        assert_eq!(
            parsed("10/Oct/2024:13:55:36 +0200"),
            Some(Stamp {
                unix: t,
                millis: None,
                zone: Zone::Given
            })
        );
        assert_eq!(parsed("10/Oct/2024:12:55:36").unwrap().zone, Zone::Assumed);
        // Syslog: this year (local time UTC+1)...
        let may = parsed("May  1 10:20:30").unwrap();
        assert_eq!(may.unix, unix(2026, 5, 1, 9, 20, 30));
        assert_eq!(may.zone, Zone::Assumed);
        assert_eq!(parsed("Dec 24 04:15:00").unwrap().unix, NOW);
        // ... within a day ahead still this year, beyond that the year before.
        assert_eq!(
            parsed("Dec 25 04:00:00").unwrap().unix,
            unix(2026, 12, 25, 3, 0, 0)
        );
        assert_eq!(
            parsed("Dec 26 04:15:01").unwrap().unix,
            unix(2025, 12, 26, 3, 15, 1)
        );
        assert_eq!(parsed("Dec  5 10:00:00.250").unwrap().millis, Some(250));
        // February 29 of a year without one: the leap year before.
        let march = unix(2025, 3, 1, 0, 0, 0);
        assert_eq!(
            parse(&chars("Feb 29 10:00:00"), march, &|_| 0).map(|stamp| stamp.unix),
            Some(unix(2024, 2, 29, 10, 0, 0))
        );
    }

    #[test]
    fn unix_times_in_seconds_and_milliseconds() {
        let epoch = |unix, millis| {
            Some(Stamp {
                unix,
                millis,
                zone: Zone::Epoch,
            })
        };
        assert_eq!(parsed("1700000000"), epoch(1_700_000_000, None));
        assert_eq!(parsed("1700000000.5"), epoch(1_700_000_000, Some(500)));
        assert_eq!(parsed("1700000000123"), epoch(1_700_000_000, Some(123)));
        for none in [
            "999999999",
            "0999999999",
            "5000000000",
            "17000000001",
            "170000000012345",
        ] {
            assert_eq!(parsed(none), None, "{none}");
        }
    }

    #[test]
    fn what_is_no_moment() {
        for none in [
            "",
            "2024-05-01",
            "10:20:30",
            "2024-02-30T10:00:00Z",
            "2023-02-29 10:00:00",
            "2024-05-01T24:00:00Z",
            "2024-05-01T10:20:30+15",
            "2024-05-01T10:20:30+02:",
            "2024-05-01T10:20:30Zx",
            "1969-12-31T23:59:59Z",
            "1970-01-01T00:30:00+01:00",
            "Foo  1 10:20:30",
            "May 32 10:20:30",
            "May  1 10:20",
            "10/Foo/2024:13:55:36",
            "١٧٠٠٠٠٠٠٠٠",
        ] {
            assert_eq!(parsed(none), None, "{none:?}");
        }
        // A leap day exists only in leap years.
        assert!(parsed("2024-02-29T10:00:00Z").is_some());
    }

    #[test]
    fn plain_numbers_are_rarely_unix_times() {
        let found = |text: &str| -> Vec<String> {
            let chars = chars(text);
            find_epochs(&chars)
                .into_iter()
                .map(|range| chars[range].iter().collect())
                .collect()
        };
        assert_eq!(found("audit(1364481363.243:24287): x"), ["1364481363.243"]);
        assert_eq!(found("ts=1700000000123 id=7"), ["1700000000123"]);
        assert_eq!(found("at 1700000000."), ["1700000000"]);
        assert_eq!(found("{\"ts\":1700000000}"), ["1700000000"]);
        for none in [
            "id 123456789",
            "v1.1700000000",
            "1.1700000000",
            "1700000000.1.2",
            "x1700000000",
            "1700000000x",
            "-1700000000",
            "12345678901",
            "9999999999",
            "17000000001234",
        ] {
            assert!(found(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn the_stamp_under_a_column() {
        let row = chars("May  1 10:20:30 host sshd: at 1700000000 ok");
        let local = |_| 0;
        let (range, stamp) = at(&row, 3, NOW, &local).unwrap();
        assert_eq!(range, 0..15);
        assert_eq!(stamp.zone, Zone::Assumed);
        let (range, stamp) = at(&row, 35, NOW, &local).unwrap();
        assert_eq!(range, 30..40);
        assert_eq!(stamp.unix, 1_700_000_000);
        assert_eq!(at(&row, 20, NOW, &local), None);
        // A time alone is coloured by log highlighting but names no moment.
        assert_eq!(at(&chars("10:20:30 x"), 2, NOW, &local), None);
    }
}
