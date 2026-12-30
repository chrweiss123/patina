// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the plugin remembers between calls (every call runs in a fresh instance): kept as a few
//! lines of text in the store. Anything unreadable falls back to the default, never to an error.

use crate::data::{alarms, Alarm, Sev, Status};

const MAX_QUERY: usize = 80;
const MAX_KEYS: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// How often the list was refreshed.
    pub tick: u32,
    /// Only this severity (a click on its tile).
    pub only: Option<Sev>,
    /// The filter chip "severity >= 5".
    pub min5: bool,
    /// The filter chip "team != storage".
    pub no_storage: bool,
    pub query: String,
    pub acked: Vec<String>,
    pub open: Vec<String>,
}

fn list(text: &str) -> Vec<String> {
    text.split(',')
        .filter(|k| !k.is_empty())
        .take(MAX_KEYS)
        .map(str::to_owned)
        .collect()
}

impl State {
    pub fn parse(text: &str) -> State {
        let mut s = State::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key {
                "tick" => s.tick = value.parse().unwrap_or(0),
                "only" => s.only = Sev::from_id(value),
                "min5" => s.min5 = value == "1",
                "no_storage" => s.no_storage = value == "1",
                "query" => s.query = value.chars().take(MAX_QUERY).collect(),
                "acked" => s.acked = list(value),
                "open" => s.open = list(value),
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        format!(
            "tick={}\nonly={}\nmin5={}\nno_storage={}\nquery={}\nacked={}\nopen={}\n",
            self.tick,
            self.only.map_or("", Sev::id),
            u8::from(self.min5),
            u8::from(self.no_storage),
            // One line: a newline in a query would start a new key.
            self.query.replace(['\n', '\r'], " "),
            self.acked.join(","),
            self.open.join(","),
        )
    }

    pub fn is_acked(&self, key: &str) -> bool {
        self.acked.iter().any(|k| k == key)
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.open.iter().any(|k| k == key)
    }

    pub fn ack(&mut self, key: &str) {
        if !self.is_acked(key) && self.acked.len() < MAX_KEYS {
            self.acked.push(key.to_owned());
        }
    }

    pub fn toggle(&mut self, key: &str, open: bool) {
        self.open.retain(|k| k != key);
        if open && self.open.len() < MAX_KEYS {
            self.open.push(key.to_owned());
        }
    }

    /// The saved filter set: "night" is both chips, "day" none.
    pub fn set(&self) -> Option<&'static str> {
        match (self.min5, self.no_storage) {
            (true, true) => Some("night"),
            (false, false) => Some("day"),
            _ => None,
        }
    }

    pub fn apply_set(&mut self, set: &str) {
        let on = set == "night";
        if on || set == "day" {
            self.min5 = on;
            self.no_storage = on;
        }
    }

    pub fn any_filter(&self) -> bool {
        self.only.is_some() || self.min5 || self.no_storage || !self.query.is_empty()
    }

    pub fn status(&self, a: &Alarm) -> Option<Status> {
        (!self.is_acked(a.key)).then_some(a.status)
    }

    /// The alarms after the filters (worst first, then the newest).
    pub fn shown(&self, all: &[Alarm], hide_acked: bool) -> Vec<Alarm> {
        let query = self.query.to_lowercase();
        let mut out: Vec<Alarm> = all
            .iter()
            .filter(|a| self.only.is_none_or(|s| a.sev == s))
            .filter(|a| !self.min5 || a.sev.level() >= 5)
            .filter(|a| !self.no_storage || a.team != "storage")
            .filter(|a| !(hide_acked && self.is_acked(a.key)))
            .filter(|a| {
                query.is_empty()
                    || [a.host, a.check, a.message]
                        .iter()
                        .any(|f| f.to_lowercase().contains(&query))
            })
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            b.sev
                .level()
                .cmp(&a.sev.level())
                .then(a.age.cmp(&b.age))
                .then(a.key.cmp(b.key))
        });
        out
    }

    /// The alarms of the current refresh.
    pub fn alarms(&self) -> Vec<Alarm> {
        alarms(self.tick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trips() {
        let s = State {
            tick: 4,
            only: Some(Sev::Critical),
            min5: true,
            no_storage: false,
            query: "web".into(),
            acked: vec!["a".into(), "b".into()],
            open: vec!["c".into()],
        };
        assert_eq!(State::parse(&s.to_text()), s);
    }

    #[test]
    fn garbage_falls_back_to_the_default() {
        assert_eq!(State::parse(""), State::default());
        assert_eq!(
            State::parse("tick=x\nonly=nope\n\u{0}\n=\n"),
            State::default()
        );
    }

    #[test]
    fn a_query_cannot_inject_another_key() {
        let s = State {
            query: "x\ntick=99".into(),
            ..State::default()
        };
        assert_eq!(State::parse(&s.to_text()).tick, 0);
    }

    #[test]
    fn filters_and_order() {
        let mut s = State::default();
        let all = alarms(0);
        let shown = s.shown(&all, false);
        assert_eq!(shown.len(), all.len());
        assert_eq!(shown[0].sev, Sev::Emergency);
        s.min5 = true;
        assert!(s.shown(&all, false).iter().all(|a| a.sev.level() >= 5));
        s.no_storage = true;
        assert!(s.shown(&all, false).iter().all(|a| a.team != "storage"));
        s.query = "NGINX".into();
        let shown = s.shown(&all, false);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].host, "web-fra-12");
        s.ack("web-fra-12");
        assert!(s.shown(&all, true).is_empty());
        assert_eq!(s.status(&shown[0]), None);
    }

    #[test]
    fn sets_are_both_chips() {
        let mut s = State::default();
        assert_eq!(s.set(), Some("day"));
        s.apply_set("night");
        assert!(s.min5 && s.no_storage);
        assert_eq!(s.set(), Some("night"));
        s.min5 = false;
        assert_eq!(s.set(), None);
        s.apply_set("bogus");
        assert!(s.no_storage);
    }

    #[test]
    fn open_and_ack_are_bounded_and_unique() {
        let mut s = State::default();
        for _ in 0..3 {
            s.ack("x");
        }
        assert_eq!(s.acked, ["x"]);
        s.toggle("y", true);
        s.toggle("y", true);
        assert_eq!(s.open, ["y"]);
        s.toggle("y", false);
        assert!(s.open.is_empty());
        for i in 0..200 {
            s.toggle(&format!("k{i}"), true);
        }
        assert_eq!(s.open.len(), MAX_KEYS);
    }
}
