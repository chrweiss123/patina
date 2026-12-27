// SPDX-License-Identifier: GPL-3.0-or-later
//! Timers of a plugin (plugin API 3): named intervals a plugin starts, changes and stops in its
//! answers (`"timers": [{"name": "poll", "every_secs": 30}]`, `every_secs: 0` stops one). Each
//! tick calls the plugin directly with the timer's name (`"call": "timer"`), so a plugin no longer
//! needs the fixed `refresh` call and its own channel to keep work going between calls.
//!
//! An API 3 plugin gets a `start` call once it is loaded, where it sets up its timers; they live
//! in memory only and end when the plugin stops. A plugin waits for one timer call at a time:
//! a tick that comes while a call is out goes next. The interval is at least the manifest's
//! `timer_min_interval` and never below [`SECS`]'s start (one second, the tick of the plugin
//! clock); a shorter one refuses the whole answer, as any answer that breaks the rules.
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::api::OutputError;
use crate::i18n::{fill, tr};

/// The interval of a timer in seconds: from the clock's tick up to a year.
pub const SECS: std::ops::RangeInclusive<u32> = 1..=31_536_000;
/// The most timers one plugin may have (a guard against a plugin that adds one each call).
pub const MAX_TIMERS: usize = 32;

/// A change an answer asks for: start or change timer `name` (`every` seconds), or stop it (0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub name: String,
    pub every: u32,
}

#[derive(Deserialize)]
struct RawAnswer {
    #[serde(default)]
    timers: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTimer {
    name: String,
    every_secs: u32,
}

fn invalid(text: String) -> OutputError {
    OutputError::Invalid(text)
}

/// The timer changes of an answer (`timers`; none without the field). `min`: the manifest's
/// shortest interval. A name that is not valid, a name twice, an interval out of range or below
/// `min` refuses the answer.
pub fn parse(bytes: &[u8], min: u32) -> Result<Vec<Spec>, OutputError> {
    let Ok(raw) = serde_json::from_slice::<RawAnswer>(bytes) else {
        // Not JSON at all: `parse_output` has said so already.
        return Ok(Vec::new());
    };
    let list: Vec<RawTimer> = match raw.timers {
        None => Vec::new(),
        Some(value) => serde_json::from_value(value).map_err(|_| {
            invalid(tr("the timers are not in the format of the plugin API").to_owned())
        })?,
    };
    if list.len() > MAX_TIMERS {
        return Err(invalid(tr("too many timers").to_owned()));
    }
    let min = min.max(*SECS.start());
    let mut specs: Vec<Spec> = Vec::with_capacity(list.len());
    for timer in list {
        if !super::valid_name(&timer.name) || specs.iter().any(|spec| spec.name == timer.name) {
            return Err(invalid(
                tr("every timer needs its own valid name").to_owned(),
            ));
        }
        if timer.every_secs != 0 && (timer.every_secs < min || timer.every_secs > *SECS.end()) {
            return Err(invalid(fill(
                tr("the timer “{name}” runs every {secs} s; at least {min} s are allowed"),
                &[
                    ("name", &timer.name),
                    ("secs", &timer.every_secs.to_string()),
                    ("min", &min.to_string()),
                ],
            )));
        }
        specs.push(Spec {
            name: timer.name,
            every: timer.every_secs,
        });
    }
    Ok(specs)
}

/// The running timers of one plugin: interval and when the next tick is due.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timers {
    list: BTreeMap<String, (u32, Instant)>,
}

impl Timers {
    /// Applies the changes of an answer: a new timer ticks first `every` seconds from `now`, one
    /// whose interval stays the same keeps its schedule, a changed one starts again. More than
    /// [`MAX_TIMERS`] refuses all changes.
    pub fn apply(&mut self, specs: Vec<Spec>, now: Instant) -> Result<(), OutputError> {
        let mut next = self.list.clone();
        for spec in specs {
            if spec.every == 0 {
                next.remove(&spec.name);
            } else if next
                .get(&spec.name)
                .is_none_or(|(every, _)| *every != spec.every)
            {
                let at = now + Duration::from_secs(u64::from(spec.every));
                next.insert(spec.name, (spec.every, at));
            }
        }
        if next.len() > MAX_TIMERS {
            return Err(invalid(tr("too many timers").to_owned()));
        }
        self.list = next;
        Ok(())
    }

    /// The timer whose tick is due longest (the next call), if any; it is scheduled again
    /// `every` seconds from `now`.
    pub fn fire(&mut self, now: Instant) -> Option<String> {
        let (name, (every, _)) = self
            .list
            .iter()
            .filter(|(_, (_, at))| *at <= now)
            .min_by_key(|(_, (_, at))| *at)
            .map(|(name, entry)| (name.clone(), *entry))?;
        self.list.insert(
            name.clone(),
            (every, now + Duration::from_secs(u64::from(every))),
        );
        Some(name)
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// The names and intervals, for tests and the log.
    #[cfg(test)]
    pub fn intervals(&self) -> Vec<(&str, u32)> {
        self.list
            .iter()
            .map(|(name, (every, _))| (name.as_str(), *every))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn specs(json: &str, min: u32) -> Result<Vec<Spec>, OutputError> {
        parse(json.as_bytes(), min)
    }

    #[test]
    fn timers_are_read_from_an_answer() {
        assert_eq!(specs("{}", 1), Ok(Vec::new()));
        assert_eq!(specs("not json", 1), Ok(Vec::new()));
        assert_eq!(
            specs(
                r#"{"timers":[{"name":"poll","every_secs":30},{"name":"old","every_secs":0}]}"#,
                5
            ),
            Ok(vec![
                Spec {
                    name: "poll".into(),
                    every: 30
                },
                Spec {
                    name: "old".into(),
                    every: 0
                }
            ])
        );
    }

    #[test]
    fn the_minimum_of_the_manifest_and_one_second_are_enforced() {
        let below = specs(r#"{"timers":[{"name":"poll","every_secs":4}]}"#, 5).unwrap_err();
        assert!(below.message().contains("at least 5 s"), "{below:?}");
        // The manifest cannot go below the floor of one second.
        assert!(specs(r#"{"timers":[{"name":"p","every_secs":1}]}"#, 0).is_ok());
        assert!(specs(r#"{"timers":[{"name":"p","every_secs":5}]}"#, 5).is_ok());
        assert!(specs(r#"{"timers":[{"name":"p","every_secs":31536001}]}"#, 1).is_err());
        for bad in [
            r#"{"timers":[{"name":"","every_secs":5}]}"#,
            r#"{"timers":[{"name":"A","every_secs":5}]}"#,
            r#"{"timers":[{"name":"a","every_secs":5},{"name":"a","every_secs":6}]}"#,
            r#"{"timers":[{"name":"a","every_secs":-1}]}"#,
            r#"{"timers":[{"name":"a","every":5}]}"#,
            r#"{"timers":"a"}"#,
        ] {
            assert!(specs(bad, 1).is_err(), "{bad}");
        }
        let many: Vec<String> = (0..=MAX_TIMERS)
            .map(|n| format!(r#"{{"name":"t{n}","every_secs":5}}"#))
            .collect();
        let many = format!(r#"{{"timers":[{}]}}"#, many.join(","));
        assert!(specs(&many, 1).is_err());
    }

    #[test]
    fn timers_fire_when_due_and_keep_or_restart_their_schedule() {
        let start = Instant::now();
        let mut timers = Timers::default();
        let spec = |name: &str, every| Spec {
            name: name.into(),
            every,
        };
        timers
            .apply(vec![spec("a", 10), spec("b", 3)], start)
            .unwrap();
        assert_eq!(timers.fire(start), None);
        let at = start + Duration::from_secs(3);
        assert_eq!(timers.fire(at).as_deref(), Some("b"));
        assert_eq!(timers.fire(at), None);
        // Both due: the one due longest goes first.
        let later = start + Duration::from_secs(10);
        assert_eq!(timers.fire(later).as_deref(), Some("b"));
        assert_eq!(timers.fire(later).as_deref(), Some("a"));
        // The same interval again keeps the schedule; a new one starts again.
        timers.apply(vec![spec("a", 10)], later).unwrap();
        assert_eq!(timers.intervals(), [("a", 10), ("b", 3)]);
        timers
            .apply(vec![spec("a", 20), spec("b", 0)], later)
            .unwrap();
        assert_eq!(timers.intervals(), [("a", 20)]);
        assert_eq!(timers.fire(later + Duration::from_secs(19)), None);
        assert_eq!(
            timers.fire(later + Duration::from_secs(20)).as_deref(),
            Some("a")
        );
        // Too many in total: nothing changes.
        let many: Vec<Spec> = (0..MAX_TIMERS).map(|n| spec(&format!("t{n}"), 5)).collect();
        assert!(timers.apply(many, later).is_err());
        assert_eq!(timers.intervals(), [("a", 20)]);
        timers.clear();
        assert!(timers.is_empty());
    }
}
