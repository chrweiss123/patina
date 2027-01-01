// SPDX-License-Identifier: GPL-3.0-or-later
//! The system state of a host (`modules/checks/state.rs`): the output of the one read-only
//! command, as a host may print it (any bytes; the first byte picks the file system threshold
//! and which checks are on). Whatever is kept stays within the limits, names are one short
//! printable line, and the lines of the card never panic.

use crate::modules::checks::engine::clean_output;
use crate::modules::checks::state::{self, Parsed};

pub fn system_state(data: &[u8]) {
    let Some((&first, rest)) = data.split_first() else {
        return;
    };
    let text = clean_output(rest);
    let Some(parsed) = state::parse(&text) else {
        return;
    };
    assert!(text.len() <= state::MAX_OUTPUT);
    let snap = match parsed {
        Parsed::Other(name) => {
            assert!(name.chars().count() <= 33 && !name.chars().any(char::is_control));
            return;
        }
        Parsed::Linux(snap) => snap,
    };
    let units = snap.units.as_deref().unwrap_or_default();
    assert!(units.len() <= state::MAX_UNITS);
    assert!(snap.disks.len() <= state::MAX_DISKS);
    for name in units.iter().chain(snap.disks.iter().map(|d| &d.mount)) {
        assert!(name.chars().count() <= 61 && !name.chars().any(char::is_control));
    }
    assert!(snap.disks.windows(2).all(|w| w[0].percent >= w[1].percent));
    assert!(snap.disks.iter().all(|d| d.percent <= 100));
    assert!(snap.cores.is_none_or(|n| (1..=65536).contains(&n)));
    assert!(snap
        .load
        .is_none_or(|l| l.iter().all(|v| v.is_finite() && *v >= 0.0)));
    let enabled: Vec<String> = state::Check::ALL
        .iter()
        .enumerate()
        .filter(|(n, _)| first >> n & 1 == 1)
        .map(|(_, c)| c.key().to_owned())
        .collect();
    let lines = state::report(&snap, &enabled, u32::from(first));
    assert_eq!(lines.len(), enabled.len());
    for line in &lines {
        assert!(!line.detail.contains('\n') && !line.short.contains('\n'));
        assert_eq!(line.attention, !line.short.is_empty());
    }
    assert!(!state::compact(&lines).contains('\n'));
}
