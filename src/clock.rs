// SPDX-License-Identifier: GPL-3.0-or-later
//! Wall-clock time for the interface: the calendar date of a Unix time (UTC), the offset of
//! the local time zone, and "14:05" in UTC or local time. Shared by the clock of the
//! performance meter, the start times of command blocks and the times of recordings, so they
//! all show the same zone.
//!
//! The local offset comes from the C library (`localtime_r`, which reads `TZ` and
//! `/etc/localtime`). Patina never changes its environment at run time, so the call is safe
//! from any thread.

/// Which time the clocks show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ClockZone {
    /// Coordinated Universal Time (the default: the same for everyone on a call).
    #[default]
    Utc,
    /// The computer's own time zone.
    Local,
}

impl ClockZone {
    pub fn id(self) -> &'static str {
        match self {
            ClockZone::Utc => "utc",
            ClockZone::Local => "local",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "utc" => Some(ClockZone::Utc),
            "local" => Some(ClockZone::Local),
            _ => None,
        }
    }

    /// The other zone.
    pub fn other(self) -> Self {
        match self {
            ClockZone::Utc => ClockZone::Local,
            ClockZone::Local => ClockZone::Utc,
        }
    }

    /// Seconds east of UTC at `unix` (0 for UTC).
    pub fn offset(self, unix: u64) -> i32 {
        match self {
            ClockZone::Utc => 0,
            ClockZone::Local => local_offset(unix),
        }
    }

    /// A wall-clock time as "12:03:04" in this zone (a time before 1970 counts as 1970).
    pub fn fmt_hms_at(self, at: std::time::SystemTime) -> String {
        let unix = at
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        fmt_hms(unix, self.offset(unix))
    }
}

/// Date and time (UTC) of seconds since the epoch: year, month, day, hour, minute, second.
pub fn civil(unix_secs: u64) -> (u64, u64, u64, u64, u64, u64) {
    let days = unix_secs / 86_400;
    let rest = unix_secs % 86_400;
    // Days since 1970-01-01 to a calendar date (proleptic Gregorian, shifted to March).
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day, rest / 3600, rest % 3600 / 60, rest % 60)
}

/// Seconds since the epoch of a date and time (UTC): the inverse of [`civil`]. `None` before the
/// epoch. The fields are not checked against their ranges (the caller does that).
pub fn unix_from_civil(
    year: u64,
    month: u64,
    day: u64,
    hour: u64,
    minute: u64,
    second: u64,
) -> Option<u64> {
    // Days from the civil date (Howard Hinnant's algorithm), the year shifted to March.
    let (y, m) = if month <= 2 {
        (year.checked_sub(1)?, month + 9)
    } else {
        (year, month - 3)
    };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146_097 + doe).checked_sub(719_468)?;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// Days in `month` of `year` (proleptic Gregorian); 0 for a month that is not 1 to 12, so
/// `(1..=month_days(year, month)).contains(&day)` checks a whole date.
pub fn month_days(year: u64, month: u64) -> u64 {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    }
}

/// Date and time of `unix` shifted by `offset` seconds (see [`civil`]); a shift before the epoch
/// gives the epoch.
pub fn civil_at(unix: u64, offset: i32) -> (u64, u64, u64, u64, u64, u64) {
    civil((unix as i64).saturating_add(i64::from(offset)).max(0) as u64)
}

/// Seconds since the epoch now (0 if the clock is before 1970).
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether the period `every` has passed since something happened: `awake` ago by the monotonic
/// clock and at `last_secs` by the wall clock (Unix seconds), `now_secs` being the wall-clock time
/// now. The monotonic clock (`Instant`, `thread::sleep`) stops while the computer sleeps; the wall
/// clock counts the sleep but may be set back. The period by either counts, so "once a day" is
/// once a calendar day on a laptop that sleeps at night, and a clock set back delays nothing by
/// more than a day awake.
pub fn period_passed(
    every: std::time::Duration,
    awake: std::time::Duration,
    last_secs: u64,
    now_secs: u64,
) -> bool {
    awake >= every || now_secs.saturating_sub(last_secs) >= every.as_secs()
}

/// Milliseconds since the epoch now (0 if the clock is before 1970).
pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The name of the computer's time zone (`Europe/Berlin`): `TZ`, else the zone file
/// `/etc/localtime` points to; empty when neither says. Nothing is read from the zone file
/// itself, and only a name of letters, digits and `_ + - /` is given back.
pub fn zone_name() -> String {
    zone_name_of(
        std::env::var("TZ").ok().as_deref(),
        std::fs::read_link("/etc/localtime")
            .ok()
            .and_then(|p| p.to_str().map(str::to_owned))
            .as_deref(),
    )
}

/// [`zone_name`] from the value of `TZ` and the target of the link `/etc/localtime`.
pub fn zone_name_of(tz: Option<&str>, link: Option<&str>) -> String {
    let named = tz
        .map(|t| t.trim().trim_start_matches(':'))
        .filter(|t| !t.is_empty())
        .map(|t| t.rsplit_once("zoneinfo/").map_or(t, |(_, name)| name))
        .or_else(|| link.and_then(|l| l.rsplit_once("zoneinfo/").map(|(_, name)| name)));
    named
        .filter(|n| {
            !n.is_empty()
                && n.len() <= 64
                && !n.starts_with('/')
                && !n.contains("..")
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-' | b'/'))
        })
        .unwrap_or_default()
        .to_owned()
}

/// Offset of the local time zone from UTC at `unix`, in seconds east (0 if it is not known).
pub fn local_offset(unix: u64) -> i32 {
    let Ok(time) = libc::time_t::try_from(unix) else {
        return 0;
    };
    // SAFETY: `tm` is plain old data, so all zeroes is a valid value; `localtime_r` only
    // writes into it and reads `time`, both valid for the call. It is the thread-safe form.
    let offset = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&time, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff
    };
    // Real offsets are within ±26 hours.
    i32::try_from(offset)
        .ok()
        .filter(|offset| offset.abs() <= 26 * 3600)
        .unwrap_or(0)
}

/// Hour and minute of `unix` shifted by `offset` seconds.
pub fn hour_minute(unix: u64, offset: i32) -> (u8, u8) {
    let (_, _, _, hour, minute, _) = civil_at(unix, offset);
    (hour as u8, minute as u8)
}

/// `14:05` for `unix` shifted by `offset` seconds.
pub fn fmt_hm(unix: u64, offset: i32) -> String {
    let (hour, minute) = hour_minute(unix, offset);
    format!("{hour:02}:{minute:02}")
}

/// `14:05:09` for `unix` shifted by `offset` seconds.
pub fn fmt_hms(unix: u64, offset: i32) -> String {
    let (_, _, _, hour, minute, second) = civil_at(unix, offset);
    format!("{hour:02}:{minute:02}:{second:02}")
}

/// `2024-05-01 10:20:30` (with `.123` when there are milliseconds) of `unix` shifted by
/// `offset` seconds.
pub fn fmt_date_time(unix: u64, millis: Option<u16>, offset: i32) -> String {
    let (year, month, day, hour, minute, second) = civil_at(unix, offset);
    let mut out = format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}");
    if let Some(millis) = millis {
        out.push_str(&format!(".{millis:03}"));
    }
    out
}

/// The short name shown next to a time: `UTC`, or the offset of local time like `+01`
/// (`+05:30` where it is not whole hours).
pub fn zone_caption(zone: ClockZone, unix: u64) -> String {
    match zone {
        ClockZone::Utc => "UTC".to_owned(),
        ClockZone::Local => offset_caption(local_offset(unix)),
    }
}

/// `+01`, `-03:30`, `+00` for an offset in seconds.
pub fn offset_caption(offset: i32) -> String {
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.unsigned_abs() / 60;
    let (hours, minutes) = (minutes / 60, minutes % 60);
    if minutes == 0 {
        format!("{sign}{hours:02}")
    } else {
        format!("{sign}{hours:02}:{minutes:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_period_counts_the_sleep_and_a_clock_set_back() {
        use std::time::Duration;
        let day = Duration::from_secs(86_400);
        let hour = Duration::from_secs(3600);
        let start = 1_800_000_000;
        // Awake for an hour, asleep for the rest of the day: the day has passed.
        assert!(!period_passed(day, hour, start, start + 86_399));
        assert!(period_passed(day, hour, start, start + 86_400));
        assert!(period_passed(day, hour, start, start + 3 * 86_400));
        // The clock set back (also before 1970): a day awake still counts.
        assert!(!period_passed(day, hour, start, start - 86_400));
        assert!(period_passed(day, day, start, start - 86_400));
        assert!(period_passed(day, day, start, 0));
    }

    #[test]
    fn moments_are_written_with_their_date() {
        assert_eq!(fmt_date_time(1_798_082_100, None, 0), "2026-12-24 03:15:00");
        assert_eq!(
            fmt_date_time(1_798_082_100, Some(7), -4 * 3600),
            "2026-12-23 23:15:00.007"
        );
    }

    #[test]
    fn month_lengths() {
        assert_eq!(month_days(2024, 2), 29);
        assert_eq!(month_days(2100, 2), 28);
        assert_eq!(month_days(2000, 2), 29);
        assert_eq!(month_days(2026, 4), 30);
        assert_eq!(month_days(2026, 12), 31);
        assert_eq!(month_days(2026, 0), 0);
        assert_eq!(month_days(2026, 13), 0);
    }

    #[test]
    fn civil_dates_are_right() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        // 2026-12-24T03:15:00Z
        assert_eq!(civil(1_798_082_100), (2026, 12, 24, 3, 15, 0));
        // A leap day.
        assert_eq!(civil(951_782_400), (2000, 2, 29, 0, 0, 0));
        // Shifted: an hour east, the day before, and clamped at the epoch.
        assert_eq!(civil_at(1_798_082_100, 3600), (2026, 12, 24, 4, 15, 0));
        assert_eq!(
            civil_at(1_798_082_100, -4 * 3600),
            (2026, 12, 23, 23, 15, 0)
        );
        assert_eq!(civil_at(10, -3600), (1970, 1, 1, 0, 0, 0));
    }

    #[test]
    fn civil_dates_go_back_to_seconds() {
        for unix in [0, 951_782_400, 1_798_082_100, 4_102_444_799] {
            let (year, month, day, hour, minute, second) = civil(unix);
            assert_eq!(
                unix_from_civil(year, month, day, hour, minute, second),
                Some(unix)
            );
        }
        // Before the epoch.
        assert_eq!(unix_from_civil(1969, 12, 31, 23, 59, 59), None);
    }

    #[test]
    fn hours_and_minutes_follow_the_offset() {
        let unix = 1_798_082_100; // 03:15 UTC
        assert_eq!(fmt_hm(unix, 0), "03:15");
        assert_eq!(fmt_hm(unix, 3600), "04:15");
        // Newfoundland in winter, and the day before.
        assert_eq!(fmt_hm(unix, -(3 * 3600 + 1800)), "23:45");
        // India: half an hour.
        assert_eq!(fmt_hm(unix, 5 * 3600 + 1800), "08:45");
        // Midnight wraps.
        assert_eq!(fmt_hm(unix + 20 * 3600 + 45 * 60, 0), "00:00");
        // Before the epoch after the shift: clamped, no panic.
        assert_eq!(fmt_hm(10, -3600), "00:00");
        // With seconds.
        assert_eq!(fmt_hms(unix + 9, 0), "03:15:09");
        assert_eq!(fmt_hms(unix + 59, 5 * 3600 + 1800), "08:45:59");
        assert_eq!(fmt_hms(10, -3600), "00:00:00");
    }

    #[test]
    fn captions_name_the_zone() {
        assert_eq!(zone_caption(ClockZone::Utc, 0), "UTC");
        assert_eq!(offset_caption(3600), "+01");
        assert_eq!(offset_caption(0), "+00");
        assert_eq!(offset_caption(-(3 * 3600 + 1800)), "-03:30");
        assert_eq!(offset_caption(5 * 3600 + 2700), "+05:45");
    }

    #[test]
    fn zones_read_and_write_their_ids() {
        for zone in [ClockZone::Utc, ClockZone::Local] {
            assert_eq!(ClockZone::from_id(zone.id()), Some(zone));
            assert_eq!(zone.other().other(), zone);
        }
        assert_eq!(ClockZone::from_id(" UTC "), Some(ClockZone::Utc));
        assert_eq!(ClockZone::from_id("gmt"), None);
        assert_eq!(ClockZone::Utc.offset(1_798_082_100), 0);
        // The local offset is within the real range, whatever zone the machine has.
        assert!(local_offset(1_798_082_100).abs() <= 26 * 3600);
    }
}

#[cfg(test)]
mod zone_name_tests {
    use super::zone_name_of;

    #[test]
    fn the_zone_comes_from_tz_or_the_link_and_is_only_a_plain_name() {
        assert_eq!(zone_name_of(Some("Europe/Berlin"), None), "Europe/Berlin");
        assert_eq!(zone_name_of(Some(":Europe/Berlin"), None), "Europe/Berlin");
        assert_eq!(
            zone_name_of(Some("/usr/share/zoneinfo/Asia/Tokyo"), None),
            "Asia/Tokyo"
        );
        assert_eq!(
            zone_name_of(None, Some("/usr/share/zoneinfo/America/New_York")),
            "America/New_York"
        );
        assert_eq!(
            zone_name_of(Some("UTC"), Some("/usr/share/zoneinfo/Europe/Berlin")),
            "UTC"
        );
        assert_eq!(zone_name_of(None, Some("/etc/other")), "");
        assert_eq!(zone_name_of(None, None), "");
        // Whatever else: nothing (a path out of the zone folder, control or odd characters).
        for bad in [
            "../../etc/passwd",
            "/etc/passwd",
            "a b",
            "a\nb",
            "é",
            &"x".repeat(65),
            "CET-1CEST,M3.5.0",
        ] {
            assert_eq!(zone_name_of(Some(bad), None), "", "{bad:?}");
        }
    }
}
