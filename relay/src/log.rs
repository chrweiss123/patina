//! The relay's log: one line per event on standard error (journald or the container log). By
//! design it holds only the time, the id of an access key and amounts of data; never client
//! addresses, relay addresses, invitation codes, keys or payloads.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub type Sink = Arc<dyn Fn(&str) + Send + Sync>;

pub fn stderr() -> Sink {
    Arc::new(|line| eprintln!("{line}"))
}

/// `line` with the current UTC time in front.
pub fn stamp(line: &str) -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{} {line}", utc(secs))
}

/// ISO 8601 UTC time of Unix seconds (days to civil date after Howard Hinnant).
pub fn utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn utc_dates() {
        assert_eq!(super::utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(super::utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(super::utc(1_798_416_000 + 3661), "2026-12-28T01:01:01Z");
    }
}
