// SPDX-License-Identifier: GPL-3.0-or-later
//! The serial console profiles: `serial.toml` (read, write, read again: what Patina writes it
//! reads back unchanged), and every line of the settings editor. Whatever is kept names only a
//! device Patina may open (`/dev/tty*`, `/dev/rfcomm*`, `/dev/serial/…`), a speed with a
//! termios constant and a name that passes the host name checks.

use crate::hosts;
use crate::serial;

/// `serial.toml`: parse, write, parse again; each line also as an editor line.
pub fn serial_profile(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let parsed = serial::parse(text);
    assert!(parsed.profiles.len() <= serial::MAX_PROFILES);
    for profile in &parsed.profiles {
        check(profile);
    }
    let written = serial::serialize(&parsed.profiles);
    let again = serial::parse(&written);
    assert_eq!(again.profiles, parsed.profiles);
    assert_eq!(again.dropped, 0);
    assert_eq!(serial::serialize(&again.profiles), written);
    for line in text.lines().take(64) {
        if let Ok(profile) = serial::parse_line(line) {
            check(&profile);
            assert_eq!(serial::parse_line(&profile.line()).as_ref(), Ok(&profile));
        }
    }
}

fn check(profile: &serial::Profile) {
    assert!(profile.problem().is_none(), "{profile:?}");
    assert!(serial::valid_device(&profile.device));
    assert!(profile.device.starts_with("/dev/") && !profile.device.contains(".."));
    assert!(hosts::launch::validate_profile_name(&profile.name));
    assert!(serial::BAUD_RATES.contains(&profile.baud));
}
