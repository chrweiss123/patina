// SPDX-License-Identifier: GPL-3.0-or-later
//! Reminders to change old secrets. The age of an entry is the time since its value last
//! changed. The limit is the global setting (`rotation_days`, 0 = off) unless the entry's note
//! has a line of its own: `rotate: 90d` (days, 1 to 3650) or `rotate: off`. The format has no
//! spare field, so the note carries it; [`with_rotation`] writes the line, [`limit_in`] reads it.
//!
//! The reminder lists names and ages, never a value.

use super::super::vault::Entry;

const DAY: i64 = 86_400;
pub const MAX_DAYS: u32 = 3650;
const KEY: &str = "rotate:";

/// The limit of one entry's note: `Some(Some(days))`, `Some(None)` for "off", `None` if the
/// note says nothing (or something that is not a valid limit: then the global limit applies).
pub fn limit_in(note: &str) -> Option<Option<u32>> {
    // The last valid line wins (an edit appends rather than searching).
    note.lines().rev().find_map(|line| {
        let rest = line.trim().strip_prefix(KEY)?.trim();
        if rest.eq_ignore_ascii_case("off") {
            return Some(None);
        }
        let days: u32 = rest.strip_suffix('d')?.trim().parse().ok()?;
        (1..=MAX_DAYS).contains(&days).then_some(Some(days))
    })
}

/// `note` with its `rotate:` line set to `limit` (`None`: the line goes, the global limit
/// applies again; `Some(None)`: "off"; `Some(Some(days))`: that many days, limited to the range).
pub fn with_rotation(note: &str, limit: Option<Option<u32>>) -> String {
    let mut lines: Vec<&str> = note
        .lines()
        .filter(|line| !line.trim().starts_with(KEY))
        .collect();
    let line = match limit {
        None => None,
        Some(None) => Some("rotate: off".to_owned()),
        Some(Some(days)) => Some(format!("rotate: {}d", days.clamp(1, MAX_DAYS))),
    };
    while lines.last().is_some_and(|last| last.trim().is_empty()) {
        lines.pop();
    }
    let mut out = lines.join("\n");
    if let Some(line) = line {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&line);
    }
    out
}

/// The limit that applies to an entry: its own, else `global_days` (0: none).
pub fn limit_days(note: &str, global_days: u32) -> Option<u32> {
    match limit_in(note) {
        Some(own) => own,
        None => (global_days > 0).then_some(global_days.min(MAX_DAYS)),
    }
}

/// A secret that is due for a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Due {
    pub name: String,
    pub age_days: u32,
    pub limit_days: u32,
}

impl Due {
    pub fn overdue_days(&self) -> u32 {
        self.age_days.saturating_sub(self.limit_days)
    }
}

/// The age in whole days of a change at `changed` (Unix seconds) as of `now`.
fn age_days(changed: i64, now: i64) -> u32 {
    u32::try_from((now.saturating_sub(changed)).max(0) / DAY).unwrap_or(u32::MAX)
}

/// The entries that are due, the most overdue first (then by name).
pub fn due<'a>(
    entries: impl Iterator<Item = (&'a str, &'a Entry)>,
    now: i64,
    global_days: u32,
) -> Vec<Due> {
    let mut list: Vec<Due> = entries
        .filter_map(|(name, entry)| {
            let limit = limit_days(entry.note(), global_days)?;
            let age = age_days(entry.changed(), now);
            (age >= limit).then(|| Due {
                name: name.to_owned(),
                age_days: age,
                limit_days: limit,
            })
        })
        .collect();
    list.sort_by(|a, b| {
        b.overdue_days()
            .cmp(&a.overdue_days())
            .then_with(|| a.name.cmp(&b.name))
    });
    list
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::modules::secrets::vault::{Approval, SecretValue};

    #[test]
    fn the_note_line_is_read_strictly() {
        assert_eq!(limit_in("rotate: 90d"), Some(Some(90)));
        assert_eq!(limit_in("  rotate:30d  "), Some(Some(30)));
        assert_eq!(limit_in("rotate: off"), Some(None));
        assert_eq!(limit_in("ROTATE: 5d"), None, "the key is lower case");
        for bad in [
            "",
            "rotate: 0d",
            "rotate: 3651d",
            "rotate: 90",
            "rotate: -1d",
            "rotate: xd",
            "rotate:",
        ] {
            assert_eq!(limit_in(bad), None, "{bad:?}");
        }
        // The last valid line wins; a broken one after it does not hide it.
        assert_eq!(limit_in("rotate: 10d\nrotate: 20d"), Some(Some(20)));
        assert_eq!(limit_in("rotate: 10d\nrotate: nonsense"), Some(Some(10)));
    }

    #[test]
    fn writing_the_line_keeps_the_rest_of_the_note() {
        assert_eq!(with_rotation("", Some(Some(90))), "rotate: 90d");
        assert_eq!(
            with_rotation("db of the shop", Some(Some(90))),
            "db of the shop\nrotate: 90d"
        );
        assert_eq!(
            with_rotation("a\nrotate: 10d\nb", Some(Some(20))),
            "a\nb\nrotate: 20d"
        );
        assert_eq!(with_rotation("a\nrotate: 10d", None), "a");
        assert_eq!(with_rotation("a", Some(None)), "a\nrotate: off");
        assert_eq!(with_rotation("", Some(Some(99_999))), "rotate: 3650d");
        for limit in [None, Some(None), Some(Some(7))] {
            let note = with_rotation("x", limit);
            assert_eq!(limit_in(&note), limit);
        }
    }

    #[test]
    fn the_own_limit_wins_over_the_global_one() {
        assert_eq!(limit_days("", 0), None);
        assert_eq!(limit_days("", 180), Some(180));
        assert_eq!(limit_days("rotate: 30d", 180), Some(30));
        assert_eq!(limit_days("rotate: 30d", 0), Some(30));
        assert_eq!(limit_days("rotate: off", 180), None);
        assert_eq!(limit_days("", 99_999), Some(MAX_DAYS));
    }

    pub(in super::super) fn entry(note: &str, changed_days_ago: i64, now: i64) -> Entry {
        Entry {
            value: SecretValue::new(b"v"),
            user: None,
            note: zeroize::Zeroizing::new(note.to_owned()),
            approval: Approval::Free,
            created: now - changed_days_ago * DAY,
            changed: now - changed_days_ago * DAY,
            used_in: Vec::new(),
        }
    }

    #[test]
    fn due_lists_the_overdue_entries_most_overdue_first_and_no_values() {
        let now = 1_800_000_000;
        let list = [
            ("fresh", entry("", 10, now)),
            ("old", entry("", 400, now)),
            ("older", entry("", 900, now)),
            ("exact", entry("", 365, now)),
            ("own", entry("rotate: 5d", 6, now)),
            ("never", entry("rotate: off", 5000, now)),
        ];
        let result = due(list.iter().map(|(n, e)| (*n, e)), now, 365);
        let names: Vec<&str> = result.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["older", "old", "own", "exact"]);
        assert_eq!(result[0].overdue_days(), 900 - 365);
        // Off globally: only the entries with a limit of their own.
        let result = due(list.iter().map(|(n, e)| (*n, e)), now, 0);
        assert_eq!(
            result.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
            ["own"]
        );
        // A clock before the change does not make an entry due.
        let result = due(list.iter().map(|(n, e)| (*n, e)), now - 10_000 * DAY, 365);
        assert!(result.is_empty());
    }
}
