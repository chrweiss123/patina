// SPDX-License-Identifier: GPL-3.0-or-later
//! The clock in every request of an API 3 plugin: the current time (UTC, milliseconds) and the
//! local time zone, its IANA name when it is known (`TZ`, else the target of `/etc/localtime`)
//! and its offset from UTC now. A plugin has no clock of its own in the sandbox.
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::sync::OnceLock;

use serde::Serialize;

/// The local time zone as a request carries it (`tz`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Zone {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Seconds east of UTC, at the time of the request.
    pub offset_secs: i32,
}

/// The zone at `unix` seconds.
pub fn zone(unix: u64) -> Zone {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    Zone {
        // Patina never changes its environment at run time: the name is read once.
        name: NAME
            .get_or_init(|| {
                name_of(
                    std::env::var("TZ").ok().as_deref(),
                    std::fs::read_link("/etc/localtime")
                        .ok()
                        .as_deref()
                        .and_then(|path| path.to_str()),
                )
            })
            .clone(),
        offset_secs: crate::clock::local_offset(unix),
    }
}

/// The IANA name from the value of `TZ` (`Europe/Berlin`, `:Europe/Berlin` or a path into a
/// `zoneinfo` folder) or, without `TZ`, from the target of `/etc/localtime`. `None` for a POSIX
/// rule such as `CET-1CEST` or anything else that is no zone name. A `posix/` or `right/` in front
/// is left out.
pub fn name_of(tz: Option<&str>, localtime: Option<&str>) -> Option<String> {
    let from_path = |path: &str| {
        path.rsplit_once("zoneinfo/")
            .map(|(_, name)| name.to_owned())
    };
    let name = match tz.map(|tz| tz.strip_prefix(':').unwrap_or(tz)) {
        Some("") | None => from_path(localtime?)?,
        Some(tz) if tz.starts_with('/') => from_path(tz)?,
        Some(tz) => tz.to_owned(),
    };
    // `posix/` and `right/` (leap seconds) are variants of the zoneinfo folder, not zone names.
    let name = ["posix/", "right/"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .map_or(name.clone(), str::to_owned);
    valid_name(&name).then_some(name)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zone_name_comes_from_tz_or_the_localtime_link() {
        let some = |name: &str| Some(name.to_owned());
        assert_eq!(name_of(Some("Europe/Berlin"), None), some("Europe/Berlin"));
        assert_eq!(name_of(Some(":Europe/Berlin"), None), some("Europe/Berlin"));
        assert_eq!(
            name_of(Some("/usr/share/zoneinfo/America/New_York"), None),
            some("America/New_York")
        );
        assert_eq!(
            name_of(None, Some("/usr/share/zoneinfo/Europe/Berlin")),
            some("Europe/Berlin")
        );
        assert_eq!(
            name_of(Some(""), Some("../usr/share/zoneinfo/Asia/Tokyo")),
            some("Asia/Tokyo")
        );
        assert_eq!(name_of(Some("Etc/GMT+1"), None), some("Etc/GMT+1"));
        assert_eq!(name_of(Some("UTC"), None), some("UTC"));
        // The variants of the zoneinfo folder (POSIX time, leap seconds) name the same zones.
        assert_eq!(
            name_of(None, Some("/usr/share/zoneinfo/posix/Europe/Berlin")),
            some("Europe/Berlin")
        );
        assert_eq!(
            name_of(Some("right/America/New_York"), None),
            some("America/New_York")
        );
        assert_eq!(name_of(Some(":posix/UTC"), None), some("UTC"));
        for none in [
            name_of(Some("CET-1CEST"), None),
            name_of(Some("EST5EDT"), None),
            name_of(Some("/etc/mytime"), None),
            name_of(None, Some("/etc/other")),
            name_of(None, None),
            name_of(Some("../x"), None),
            name_of(Some("a b"), None),
        ] {
            assert_eq!(none, None);
        }
        let zone = zone(1_700_000_000);
        assert!(zone.offset_secs.abs() <= 14 * 3600);
    }
}
