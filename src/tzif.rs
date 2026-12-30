// SPDX-License-Identifier: GPL-3.0-or-later
//! Named time zones from the system's time zone database (`/usr/share/zoneinfo`, or `TZDIR`):
//! the offset from UTC and the abbreviation of a zone such as `America/New_York` at a given
//! time, for the extra clocks of the performance meter.
//!
//! Reads TZif files (RFC 8536, versions 1 to 4): the transitions, the local time types and the
//! POSIX TZ rule in the footer, which gives the times after the last transition (most files are
//! "slim" and stop listing transitions once the rule covers them). Leap seconds are ignored, as
//! in Unix time. No network; a zone name is checked before it becomes a path.
//!
//! Plain Rust (compiled in the fuzz crate too).

use crate::clock::{civil, month_days, unix_from_civil};

/// The largest TZif file read (the biggest in the database are about 3 KiB "slim", 10 KiB "fat").
const MAX_FILE: u64 = 256 * 1024;

/// One local time type: seconds east of UTC and the abbreviation (`CET`, `-03`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Kind {
    offset: i32,
    abbr: String,
}

/// A zone as read from its TZif file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tz {
    /// Transition times (Unix seconds, ascending) and the index of the type from then on.
    transitions: Vec<(i64, usize)>,
    kinds: Vec<Kind>,
    /// The rule for the times after the last transition.
    rule: Option<Rule>,
}

impl Tz {
    /// Offset from UTC (seconds east) and abbreviation at `unix`.
    pub fn at(&self, unix: i64) -> (i32, &str) {
        let after_last = self.transitions.last().is_none_or(|(at, _)| unix >= *at);
        if let (true, Some(rule)) = (after_last, &self.rule) {
            return rule.at(unix);
        }
        let index = match self.transitions.partition_point(|(at, _)| *at <= unix) {
            // Before the first transition: the first type (RFC 8536, 3.2).
            0 => 0,
            n => self.transitions[n - 1].1,
        };
        let kind = &self.kinds[index];
        (kind.offset, &kind.abbr)
    }
}

/// The folder of the zone database.
fn zoneinfo() -> std::path::PathBuf {
    std::env::var_os("TZDIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| "/usr/share/zoneinfo".into(), Into::into)
}

/// The zone `name` from the system database (`None`: no valid name, no such zone, or no
/// readable TZif file).
/// Whether `name` can be an IANA zone name (`Europe/Berlin`, `UTC`, `Etc/GMT+1`): a relative
/// path of plain parts, so it can be looked up under a `zoneinfo` folder safely.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('/')
        && !name.split('/').any(|part| part.is_empty() || part == "." || part == "..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+'))
        // A POSIX rule (`CET-1CEST`, `EST5EDT`) has digits after letters outside an `Etc/` name.
        && (name.starts_with("Etc/") || !name.bytes().any(|b| b.is_ascii_digit()))
}

pub fn load(name: &str) -> Option<Tz> {
    use std::io::Read;
    if !valid_name(name) {
        return None;
    }
    let file = std::fs::File::open(zoneinfo().join(name)).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE).read_to_end(&mut bytes).ok()?;
    parse(&bytes)
}

/// Big-endian reader over a byte slice.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        if count > self.bytes.len() {
            return None;
        }
        let (head, rest) = self.bytes.split_at(count);
        self.bytes = rest;
        Some(head)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
}

/// The six counts of a TZif header.
struct Counts {
    isut: usize,
    isstd: usize,
    leap: usize,
    time: usize,
    kind: usize,
    chars: usize,
}

fn header(reader: &mut Reader) -> Option<(u8, Counts)> {
    let head = reader.take(20)?;
    if &head[..4] != b"TZif" {
        return None;
    }
    let mut count = || reader.u32().and_then(|n| usize::try_from(n).ok());
    let counts = Counts {
        isut: count()?,
        isstd: count()?,
        leap: count()?,
        time: count()?,
        kind: count()?,
        chars: count()?,
    };
    Some((head[4], counts))
}

/// A TZif file (`None` if it is not one or does not hold together).
pub fn parse(bytes: &[u8]) -> Option<Tz> {
    let mut reader = Reader { bytes };
    let (version, counts) = header(&mut reader)?;
    let (counts, wide) = if version >= b'2' {
        // Skip the 32-bit block: the 64-bit one after the second header has everything.
        let skip = counts.time * 5
            + counts.kind * 6
            + counts.chars
            + counts.leap * 8
            + counts.isstd
            + counts.isut;
        reader.take(skip)?;
        (header(&mut reader)?.1, true)
    } else {
        (counts, false)
    };
    if counts.kind == 0 || counts.kind > 256 || counts.chars == 0 {
        return None;
    }
    let width = if wide { 8 } else { 4 };
    let times = reader.take(counts.time.checked_mul(width)?)?;
    let indices = reader.take(counts.time)?;
    let infos = reader.take(counts.kind * 6)?;
    let chars = reader.take(counts.chars)?;
    reader.take(counts.leap.checked_mul(width + 4)? + counts.isstd + counts.isut)?;
    let mut kinds = Vec::with_capacity(counts.kind);
    for info in infos.chunks_exact(6) {
        let offset = i32::from_be_bytes([info[0], info[1], info[2], info[3]]);
        let at = usize::from(info[5]);
        // RFC 8536: -2^31 is not allowed; real offsets are within a day.
        if offset.unsigned_abs() > 26 * 3600 || at >= chars.len() {
            return None;
        }
        let abbr = &chars[at..];
        let end = abbr.iter().position(|b| *b == 0).unwrap_or(abbr.len());
        kinds.push(Kind {
            offset,
            abbr: clean_abbr(&abbr[..end]),
        });
    }
    let mut transitions = Vec::with_capacity(counts.time);
    for (time, index) in times.chunks_exact(width).zip(indices) {
        let at = if wide {
            i64::from_be_bytes(time.try_into().ok()?)
        } else {
            i64::from(i32::from_be_bytes(time.try_into().ok()?))
        };
        let index = usize::from(*index);
        if index >= kinds.len() || transitions.last().is_some_and(|(last, _)| *last >= at) {
            return None;
        }
        transitions.push((at, index));
    }
    // The footer: `\n<POSIX TZ string>\n` (version 2 and later).
    let rule = if wide {
        let rest = reader.bytes;
        rest.strip_prefix(b"\n")
            .and_then(|rest| {
                rest.iter()
                    .position(|b| *b == b'\n')
                    .map(|end| &rest[..end])
            })
            .and_then(|text| std::str::from_utf8(text).ok())
            .and_then(Rule::parse)
    } else {
        None
    };
    Some(Tz {
        transitions,
        kinds,
        rule,
    })
}

/// An abbreviation as shown: printable ASCII only, at most 6 characters.
fn clean_abbr(bytes: &[u8]) -> String {
    bytes
        .iter()
        .filter(|b| b.is_ascii_graphic())
        .take(6)
        .map(|b| char::from(*b))
        .collect()
}

/// A day of the year in a POSIX TZ rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Day {
    /// `Jn`: day 1 to 365, February 29 never counted.
    Julian(u16),
    /// `n`: day 0 to 365, February 29 counted.
    Zero(u16),
    /// `Mm.w.d`: weekday `d` (0 Sunday) of week `w` (5: the last) of month `m`.
    Month(u8, u8, u8),
}

/// A change of a POSIX TZ rule: the day and the local time of day (seconds, may be negative
/// or beyond a day in RFC 8536's extension).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Change {
    day: Day,
    time: i32,
}

/// The POSIX TZ rule of a TZif footer (`CET-1CEST,M3.5.0,M10.5.0/3`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    std: Kind,
    /// Summer time with its start and end.
    dst: Option<(Kind, Change, Change)>,
}

/// A cursor over the characters of a TZ string.
struct Text<'a> {
    rest: &'a str,
}

impl Text<'_> {
    fn eat(&mut self, c: char) -> bool {
        match self.rest.strip_prefix(c) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    /// Up to `max` digits as a number (`None` without any).
    fn number(&mut self, max: usize) -> Option<u32> {
        let len = self
            .rest
            .bytes()
            .take(max)
            .take_while(u8::is_ascii_digit)
            .count();
        let value = self.rest[..len].parse().ok()?;
        self.rest = &self.rest[len..];
        Some(value)
    }

    /// A zone abbreviation: three or more letters, or anything of letters, digits, `+` and `-`
    /// in angle brackets.
    fn name(&mut self) -> Option<String> {
        if self.eat('<') {
            let len = self.rest.find('>')?;
            let name = &self.rest[..len];
            let ok = name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-');
            if !ok || name.is_empty() {
                return None;
            }
            let name = clean_abbr(name.as_bytes());
            self.rest = &self.rest[len + 1..];
            return Some(name);
        }
        let len = self
            .rest
            .bytes()
            .take_while(u8::is_ascii_alphabetic)
            .count();
        if len < 3 {
            return None;
        }
        let name = clean_abbr(&self.rest.as_bytes()[..len]);
        self.rest = &self.rest[len..];
        Some(name)
    }

    /// `[+-]hh[:mm[:ss]]` with hours up to `max_hours`, in seconds.
    fn duration(&mut self, max_hours: u32) -> Option<i32> {
        let negative = self.eat('-');
        if !negative {
            self.eat('+');
        }
        let hours = self.number(3).filter(|h| *h <= max_hours)?;
        let mut seconds = hours * 3600;
        if self.eat(':') {
            seconds += self.number(2).filter(|m| *m <= 59)? * 60;
            if self.eat(':') {
                seconds += self.number(2).filter(|s| *s <= 59)?;
            }
        }
        let seconds = i32::try_from(seconds).ok()?;
        Some(if negative { -seconds } else { seconds })
    }

    fn change(&mut self) -> Option<Change> {
        let day = if self.eat('M') {
            let month = self.number(2).filter(|m| (1..=12).contains(m))?;
            let week = self
                .eat('.')
                .then(|| self.number(1))
                .flatten()
                .filter(|w| (1..=5).contains(w))?;
            let weekday = self
                .eat('.')
                .then(|| self.number(1))
                .flatten()
                .filter(|d| *d <= 6)?;
            Day::Month(month as u8, week as u8, weekday as u8)
        } else if self.eat('J') {
            Day::Julian(self.number(3).filter(|n| (1..=365).contains(n))? as u16)
        } else {
            Day::Zero(self.number(3).filter(|n| *n <= 365)? as u16)
        };
        let time = if self.eat('/') {
            self.duration(167)?
        } else {
            2 * 3600
        };
        Some(Change { day, time })
    }
}

impl Rule {
    fn parse(text: &str) -> Option<Rule> {
        let mut text = Text { rest: text };
        let std_name = text.name()?;
        // POSIX counts west of UTC as positive: `CET-1` is an hour east.
        let std_offset = -text.duration(24)?;
        let std = Kind {
            offset: std_offset,
            abbr: std_name,
        };
        if text.rest.is_empty() {
            return Some(Rule { std, dst: None });
        }
        let dst_name = text.name()?;
        let dst_offset = if text.rest.starts_with(',') {
            std_offset + 3600
        } else {
            -text.duration(24)?
        };
        // shortcut: a summer time without dates (POSIX's implementation-defined default) counts
        // as none; TZif footers always give the dates.
        if !text.eat(',') {
            return text.rest.is_empty().then_some(Rule { std, dst: None });
        }
        let start = text.change()?;
        let end = text.eat(',').then(|| text.change()).flatten()?;
        if !text.rest.is_empty() {
            return None;
        }
        let dst = Kind {
            offset: dst_offset,
            abbr: dst_name,
        };
        Some(Rule {
            std,
            dst: Some((dst, start, end)),
        })
    }

    fn at(&self, unix: i64) -> (i32, &str) {
        let Some((dst, start, end)) = &self.dst else {
            return (self.std.offset, &self.std.abbr);
        };
        // Some 35,000 years either way: beyond any calendar of interest, and the arithmetic
        // below stays far from overflowing.
        let unix = unix.clamp(-(1 << 40), 1 << 40);
        let year = civil(unix.saturating_add(i64::from(self.std.offset)).max(0) as u64).0;
        // The changes are given in the local time in force before them.
        let begins = change_at(year, *start) - i64::from(self.std.offset);
        let ends = change_at(year, *end) - i64::from(dst.offset);
        let summer = if begins < ends {
            (begins..ends).contains(&unix)
        } else {
            !(ends..begins).contains(&unix)
        };
        let kind = if summer { dst } else { &self.std };
        (kind.offset, &kind.abbr)
    }
}

/// The local wall-clock time of a change in `year`, as seconds since the epoch counted as if
/// local time were UTC.
fn change_at(year: u64, change: Change) -> i64 {
    let new_year = unix_from_civil(year, 1, 1, 0, 0, 0).unwrap_or(0) as i64;
    let day_of_year = match change.day {
        Day::Julian(n) => i64::from(n) - 1 + i64::from(month_days(year, 2) == 29 && n >= 60),
        Day::Zero(n) => i64::from(n),
        Day::Month(month, week, weekday) => {
            let month = u64::from(month);
            let first = unix_from_civil(year, month, 1, 0, 0, 0).unwrap_or(0) as i64;
            let first_day = first.div_euclid(86_400);
            // 1970-01-01 was a Thursday (4).
            let first_weekday = (first_day + 4).rem_euclid(7);
            let mut day =
                (i64::from(weekday) - first_weekday).rem_euclid(7) + 7 * (i64::from(week) - 1);
            while day >= month_days(year, month) as i64 {
                day -= 7;
            }
            (first - new_year) / 86_400 + day
        }
    };
    new_year + day_of_year * 86_400 + i64::from(change.time)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A version 2 TZif file with the given transitions, types and footer.
    pub(crate) fn build(transitions: &[(i64, u8)], kinds: &[(i32, &str)], footer: &str) -> Vec<u8> {
        let mut chars = Vec::new();
        let mut infos = Vec::new();
        for (offset, abbr) in kinds {
            infos.extend_from_slice(&offset.to_be_bytes());
            infos.push(0);
            infos.push(chars.len() as u8);
            chars.extend_from_slice(abbr.as_bytes());
            chars.push(0);
        }
        let header = |version: u8, times: usize| {
            let mut out = b"TZif".to_vec();
            out.push(version);
            out.extend_from_slice(&[0; 15]);
            for count in [0, 0, 0, times, kinds.len(), chars.len()] {
                out.extend_from_slice(&(count as u32).to_be_bytes());
            }
            out
        };
        // An empty 32-bit block (allowed: readers of version 2 use the 64-bit one).
        let mut out = header(b'2', 0);
        out.extend_from_slice(&infos);
        out.extend_from_slice(&chars);
        out.extend(header(b'2', transitions.len()));
        for (at, _) in transitions {
            out.extend_from_slice(&at.to_be_bytes());
        }
        out.extend(transitions.iter().map(|(_, index)| *index));
        out.extend_from_slice(&infos);
        out.extend_from_slice(&chars);
        out.push(b'\n');
        out.extend_from_slice(footer.as_bytes());
        out.push(b'\n');
        out
    }

    /// Berlin as a "slim" file would have it: one old transition, then the rule.
    pub(crate) fn berlin() -> Tz {
        let bytes = build(
            &[(-2_422_054_408, 1)],
            &[(3208, "LMT"), (3600, "CET"), (7200, "CEST")],
            "CET-1CEST,M3.5.0,M10.5.0/3",
        );
        parse(&bytes).expect("Berlin")
    }

    #[test]
    fn the_footer_rule_gives_summer_and_winter_time() {
        let berlin = berlin();
        // 2026-12-24 03:15 UTC: winter.
        assert_eq!(berlin.at(1_798_082_100), (3600, "CET"));
        // 2026-07-01 12:00 UTC: summer.
        assert_eq!(berlin.at(1_782_907_200), (7200, "CEST"));
        // Summer time 2026 starts on 29 March at 01:00 UTC and ends on 25 October at 01:00 UTC.
        let start = unix_from_civil(2026, 3, 29, 1, 0, 0).unwrap() as i64;
        let end = unix_from_civil(2026, 10, 25, 1, 0, 0).unwrap() as i64;
        assert_eq!(berlin.at(start - 1).0, 3600);
        assert_eq!(berlin.at(start).0, 7200);
        assert_eq!(berlin.at(end - 1).0, 7200);
        assert_eq!(berlin.at(end).0, 3600);
        // Before the first transition: the first type.
        assert_eq!(berlin.at(-3_000_000_000), (3208, "LMT"));
    }

    #[test]
    fn southern_rules_and_other_day_forms() {
        // Sydney: summer from the first Sunday in October to the first Sunday in April.
        let rule = Rule::parse("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert_eq!(rule.at(1_798_082_100), (11 * 3600, "AEDT"));
        assert_eq!(rule.at(1_782_907_200), (10 * 3600, "AEST"));
        // Angle brackets, minutes, Julian days and an hour count beyond a day.
        let rule = Rule::parse("<-03>3<-02>,J60/-1,300/49").unwrap();
        assert_eq!(rule.std.abbr, "-03");
        assert_eq!(rule.at(1_798_082_100).0, -3 * 3600);
        let rule = Rule::parse("<+0545>-5:45").unwrap();
        assert_eq!(rule.at(0), (5 * 3600 + 45 * 60, "+0545"));
        assert_eq!(Rule::parse("UTC0").unwrap().at(0), (0, "UTC"));
        for bad in [
            "",
            "AB1",
            "CET",
            "CET-1CEST,M3.5.0",
            "CET-1CEST,M13.1.0,M10.5.0",
            "<>1",
            "CET-25",
        ] {
            assert_eq!(Rule::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn transitions_are_used_before_the_rule() {
        let bytes = build(
            &[(0, 0), (1_000_000, 1), (2_000_000, 0)],
            &[(-5 * 3600, "EST"), (-4 * 3600, "EDT")],
            "",
        );
        let tz = parse(&bytes).unwrap();
        assert_eq!(tz.at(500_000), (-5 * 3600, "EST"));
        assert_eq!(tz.at(1_500_000), (-4 * 3600, "EDT"));
        // After the last one without a rule: the last type stays.
        assert_eq!(tz.at(9_000_000), (-5 * 3600, "EST"));
    }

    #[test]
    fn broken_files_are_refused() {
        let good = build(&[(0, 0)], &[(0, "UTC")], "UTC0");
        assert!(parse(&good).is_some());
        for cut in [0, 10, 44, good.len() / 2] {
            assert_eq!(parse(&good[..cut]), None, "{cut}");
        }
        let mut wrong = good.clone();
        wrong[0] = b'X';
        assert_eq!(parse(&wrong), None);
        // A type index beyond the types, and transitions out of order.
        assert_eq!(parse(&build(&[(0, 1)], &[(0, "UTC")], "")), None);
        assert_eq!(parse(&build(&[(5, 0), (5, 0)], &[(0, "UTC")], "")), None);
        // An offset beyond a day.
        assert_eq!(parse(&build(&[], &[(i32::MIN, "X")], "")), None);
    }

    #[test]
    fn zones_load_from_the_database_by_checked_name_only() {
        for bad in ["../etc/passwd", "/etc/localtime", "", "Europe/../../x"] {
            assert_eq!(load(bad), None, "{bad}");
        }
        // The real database where the system has one (not every container does).
        if std::path::Path::new("/usr/share/zoneinfo/Asia/Tokyo").is_file()
            && std::env::var_os("TZDIR").is_none()
        {
            let tokyo = load("Asia/Tokyo").expect("Tokyo");
            assert_eq!(tokyo.at(1_798_082_100), (9 * 3600, "JST"));
            let new_york = load("America/New_York").expect("New York");
            assert_eq!(new_york.at(1_798_082_100), (-5 * 3600, "EST"));
            assert_eq!(new_york.at(1_782_907_200), (-4 * 3600, "EDT"));
            let berlin = load("Europe/Berlin").expect("Berlin");
            assert_eq!(berlin.at(1_782_907_200), (7200, "CEST"));
            assert_eq!(berlin.at(4_100_000_000), (3600, "CET"));
        }
    }
}
