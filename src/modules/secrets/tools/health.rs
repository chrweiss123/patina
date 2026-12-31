// SPDX-License-Identifier: GPL-3.0-or-later
//! The health check of the vault: what looks neglected, as findings with names and numbers.
//!
//! * **Duplicate**: entries with the same value. Found without ever holding or printing a value
//!   twice: each value goes through HMAC-SHA-256 under a key made for this run, the digests are
//!   sorted and neighbours are compared in constant time, then the digests and the key are
//!   wiped. A finding names the entries, never the value.
//! * **Old**: the value is older than its limit (the global limit, or the entry's own
//!   `rotate:` line, see `rotation.rs`).
//! * **Unused**: nobody read it for a long time, judged by the access log (`Usage`). The log
//!   is bounded; if it does not reach back far enough to say, this check is skipped and the
//!   report says so (`unused_checked`), rather than calling everything unused.
//! * **No place of use**: the entry has no "Used at" (`used_in`), so a script or the password
//!   filler cannot find it by itself.
//!
//! Data in, data out: the entries, the usage, `now` and the limits come in.

use std::collections::HashMap;

use aws_lc_rs::hmac;
use zeroize::Zeroizing;

use super::super::access::log::{Decision, Record};
use super::super::vault::{ct_eq, Entry};
use super::super::vault2::crypto::random;
use super::rotation;

const DAY: u64 = 86_400;
/// The default age of "old" without a setting: a year.
pub const DEFAULT_OLD_DAYS: u32 = 365;
/// The default time without a read for "unused": half a year.
pub const DEFAULT_UNUSED_DAYS: u32 = 180;

/// What was read when: from the access log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// The last allowed read of each secret (Unix seconds), by name.
    pub last_read: HashMap<String, u64>,
    /// The time of the oldest record the log still has (`None`: the log is empty).
    pub log_since: Option<u64>,
}

impl Usage {
    pub fn from_log<'a>(records: impl Iterator<Item = &'a Record>) -> Usage {
        let mut usage = Usage::default();
        for record in records {
            usage.log_since = Some(usage.log_since.map_or(record.time, |t| t.min(record.time)));
            if record.decision != Decision::Allowed {
                continue;
            }
            for name in record.names.split(',').filter(|name| !name.is_empty()) {
                let last = usage.last_read.entry(name.to_owned()).or_insert(0);
                *last = (*last).max(record.time);
            }
        }
        usage
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// "Old" from this many days (0: only entries with a limit of their own).
    pub old_days: u32,
    /// "Unused" after this many days without a read (0: the check is off).
    pub unused_days: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            old_days: DEFAULT_OLD_DAYS,
            unused_days: DEFAULT_UNUSED_DAYS,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finding {
    /// These entries (two or more) have the same value.
    Duplicate {
        names: Vec<String>,
    },
    Old {
        name: String,
        age_days: u32,
    },
    /// `days`: since the last read, or since the entry was made if it was never read.
    Unused {
        name: String,
        days: u32,
    },
    NoPlaceOfUse {
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub findings: Vec<Finding>,
    /// The log reached back far enough to judge "unused".
    pub unused_checked: bool,
}

fn days_between(later: u64, earlier: u64) -> u32 {
    u32::try_from(later.saturating_sub(earlier) / DAY).unwrap_or(u32::MAX)
}

/// The groups of entries with equal values, each group sorted by name, the groups by their first
/// name.
fn duplicates<'a>(entries: &[(&'a str, &'a Entry)]) -> Vec<Vec<String>> {
    let Ok(key) = random::<32>().map(Zeroizing::new) else {
        // No key, no check: never fall back to comparing values directly or unkeyed.
        return Vec::new();
    };
    let key = hmac::Key::new(hmac::HMAC_SHA256, &*key);
    let mut digests: Vec<([u8; 32], &str)> = entries
        .iter()
        .map(|(name, entry)| {
            let tag = hmac::sign(&key, entry.value().as_bytes());
            let mut digest = [0u8; 32];
            digest.copy_from_slice(tag.as_ref());
            (digest, *name)
        })
        .collect();
    // The digests are keyed and random to everyone else: sorting them leaks nothing about the
    // values; equal digests come together.
    digests.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for index in 0..digests.len() {
        let same = index > 0 && ct_eq(&digests[index - 1].0, &digests[index].0);
        if !same && current.len() > 1 {
            groups.push(current.iter().map(|n| (*n).to_owned()).collect());
        }
        if !same {
            current.clear();
        }
        current.push(digests[index].1);
    }
    if current.len() > 1 {
        groups.push(current.iter().map(|n| (*n).to_owned()).collect());
    }
    for digest in &mut digests {
        zeroize::Zeroize::zeroize(&mut digest.0);
    }
    for group in &mut groups {
        group.sort();
    }
    groups.sort();
    groups
}

/// The report for `entries` (name and entry) at `now` (Unix seconds).
pub fn check<'a>(
    entries: impl Iterator<Item = (&'a str, &'a Entry)>,
    usage: &Usage,
    now: u64,
    limits: Limits,
) -> Report {
    let entries: Vec<(&str, &Entry)> = entries.collect();
    let mut findings: Vec<Finding> = duplicates(&entries)
        .into_iter()
        .map(|names| Finding::Duplicate { names })
        .collect();
    let unused_checked = limits.unused_days > 0
        && usage
            .log_since
            .is_some_and(|since| now.saturating_sub(since) >= u64::from(limits.unused_days) * DAY);
    let mut sorted = entries;
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    for (name, entry) in &sorted {
        let changed = u64::try_from(entry.changed()).unwrap_or(0);
        let created = u64::try_from(entry.created()).unwrap_or(0);
        if let Some(limit) = rotation::limit_days(entry.note(), limits.old_days) {
            let age = days_between(now, changed);
            if age >= limit {
                findings.push(Finding::Old {
                    name: (*name).to_owned(),
                    age_days: age,
                });
            }
        }
        if unused_checked {
            let last = usage
                .last_read
                .get(*name)
                .copied()
                .unwrap_or(0)
                .max(created);
            let days = days_between(now, last);
            if days >= limits.unused_days {
                findings.push(Finding::Unused {
                    name: (*name).to_owned(),
                    days,
                });
            }
        }
        if entry.used_in().is_empty() {
            findings.push(Finding::NoPlaceOfUse {
                name: (*name).to_owned(),
            });
        }
    }
    Report {
        findings,
        unused_checked,
    }
}

#[cfg(test)]
mod tests {
    use super::super::rotation::tests::entry as base_entry;
    use super::*;
    use crate::modules::secrets::vault::SecretValue;

    const NOW: u64 = 1_800_000_000;

    fn entry(value: &str, changed_days_ago: i64, used: &[&str]) -> Entry {
        let mut entry = base_entry("", changed_days_ago, NOW as i64);
        entry.value = SecretValue::new(value.as_bytes());
        entry.used_in = used.iter().map(|s| (*s).to_owned()).collect();
        entry
    }

    fn record(days_ago: u64, decision: Decision, names: &str) -> Record {
        Record {
            time: NOW - days_ago * DAY,
            decision,
            level: None,
            names: names.to_owned(),
            pid: 1,
            exe: "x".into(),
            parent: "y".into(),
        }
    }

    fn report(list: &[(&str, Entry)], usage: &Usage, limits: Limits) -> Report {
        check(list.iter().map(|(n, e)| (*n, e)), usage, NOW, limits)
    }

    #[test]
    fn equal_values_are_found_in_groups_and_nothing_else_is_called_equal() {
        let list = [
            ("a", entry("same", 1, &["h"])),
            ("b", entry("other", 1, &["h"])),
            ("c", entry("same", 1, &["h"])),
            ("d", entry("same", 1, &["h"])),
            ("e", entry("Same", 1, &["h"])),
            ("f", entry("x", 1, &["h"])),
            ("g", entry("x", 1, &["h"])),
        ];
        let result = report(&list, &Usage::default(), Limits::default());
        assert_eq!(
            result.findings,
            [
                Finding::Duplicate {
                    names: vec!["a".into(), "c".into(), "d".into()]
                },
                Finding::Duplicate {
                    names: vec!["f".into(), "g".into()]
                },
            ]
        );
        // No value in anything printed.
        let printed = format!("{result:?}");
        assert!(!printed.contains("same") && !printed.contains("other"));
    }

    #[test]
    fn old_entries_follow_the_global_and_the_own_limit() {
        let mut own = entry("a", 10, &["h"]);
        own.note = zeroize::Zeroizing::new("rotate: 5d".to_owned());
        let list = [
            ("new", entry("1", 10, &["h"])),
            ("old", entry("2", 400, &["h"])),
            ("own", own),
        ];
        let result = report(&list, &Usage::default(), Limits::default());
        assert_eq!(
            result.findings,
            [
                Finding::Old {
                    name: "old".into(),
                    age_days: 400
                },
                Finding::Old {
                    name: "own".into(),
                    age_days: 10
                },
            ]
        );
        let off = report(
            &list,
            &Usage::default(),
            Limits {
                old_days: 0,
                unused_days: 0,
            },
        );
        assert_eq!(
            off.findings,
            [Finding::Old {
                name: "own".into(),
                age_days: 10
            }]
        );
    }

    #[test]
    fn unused_is_judged_by_the_log_and_only_when_the_log_reaches_back_far_enough() {
        let list = [
            ("read", entry("1", 300, &["h"])),
            ("idle", entry("2", 300, &["h"])),
            ("young", entry("3", 20, &["h"])),
        ];
        let limits = Limits {
            old_days: 0,
            unused_days: 180,
        };
        // The log reaches back 250 days: enough.
        let log = [
            record(250, Decision::Allowed, "read"),
            record(30, Decision::Allowed, "read,other"),
            record(100, Decision::DeniedUser, "idle"),
        ];
        let usage = Usage::from_log(log.iter());
        assert_eq!(usage.last_read["read"], NOW - 30 * DAY);
        assert!(
            !usage.last_read.contains_key("idle"),
            "a denied read is no use"
        );
        let result = report(&list, &usage, limits);
        assert!(result.unused_checked);
        assert_eq!(
            result.findings,
            [Finding::Unused {
                name: "idle".into(),
                days: 300
            }]
        );
        // A log of 20 days says nothing about half a year: no claim.
        let short = Usage::from_log([record(20, Decision::Allowed, "read")].iter());
        let result = report(&list, &short, limits);
        assert!(!result.unused_checked && result.findings.is_empty());
        // No log at all: no claim either.
        assert!(!report(&list, &Usage::default(), limits).unused_checked);
    }

    #[test]
    fn an_entry_without_a_place_of_use_is_listed_by_name() {
        let list = [
            ("a", entry("1", 1, &[])),
            ("b", entry("2", 1, &["ssh://h"])),
        ];
        let result = report(
            &list,
            &Usage::default(),
            Limits {
                old_days: 0,
                unused_days: 0,
            },
        );
        assert_eq!(
            result.findings,
            [Finding::NoPlaceOfUse { name: "a".into() }]
        );
    }

    #[test]
    fn a_large_vault_is_checked_quickly_and_an_empty_one_is_clean() {
        assert!(check(
            std::iter::empty(),
            &Usage::default(),
            NOW,
            Limits::default()
        )
        .findings
        .is_empty());
        let list: Vec<(String, Entry)> = (0..3000)
            .map(|n| (format!("n{n}"), entry(&format!("v{}", n % 1500), 1, &["h"])))
            .collect();
        let result = check(
            list.iter().map(|(n, e)| (n.as_str(), e)),
            &Usage::default(),
            NOW,
            Limits::default(),
        );
        assert_eq!(result.findings.len(), 1500);
    }
}
