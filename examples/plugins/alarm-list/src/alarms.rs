// SPDX-License-Identifier: MIT OR Apache-2.0
//! The alarms: what the server answers, and the copy the plugin keeps in its store.
//!
//! Adapt this module to your system: [`Wire`] and [`Alarm`] are the fields of your server's
//! answer (serde ignores every other field), [`Severity`] its levels. Everything else in the
//! plugin works on [`Alarm`].

use serde::{Deserialize, Serialize};

/// The longest alarm id the plugin keeps (it becomes the key of a list item, at most 512 bytes).
const MAX_ID: usize = 200;

/// What the server answers: `{"alarms": [{"id": …, "host": …, …}, …]}`.
#[derive(Deserialize)]
struct Wire {
    alarms: Vec<Alarm>,
}

/// One open alarm.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarm {
    pub id: String,
    pub host: String,
    #[serde(default)]
    pub severity: Severity,
    /// The service or check that raised it (`disk`, `backup`, …).
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub text: String,
    /// When it was raised, in Unix seconds (0: unknown).
    #[serde(default)]
    pub since: u64,
    /// Where it stands: `escalated`, `assigned`, … (empty: open). The fields from here on are
    /// optional: a server without them, or a cache of an older version, reads as well.
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub team: String,
    #[serde(default)]
    pub assignee: String,
    #[serde(default)]
    pub escalated_to: String,
    /// The monitoring system that raised it.
    #[serde(default)]
    pub monitoring: String,
    #[serde(default)]
    pub site: String,
}

/// How bad an alarm is, in rising order. A level the plugin does not know counts as `Info`, so
/// a new level on the server never breaks the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum Severity {
    #[default]
    Info,
    Minor,
    Major,
    Critical,
    Emergency,
}

impl From<String> for Severity {
    fn from(text: String) -> Self {
        match text.to_ascii_lowercase().as_str() {
            "emergency" => Severity::Emergency,
            "critical" => Severity::Critical,
            "major" => Severity::Major,
            "minor" | "warning" => Severity::Minor,
            _ => Severity::Info,
        }
    }
}

impl Severity {
    /// From highest to lowest: the order of the tiles and of the list.
    pub const ALL: [Severity; 5] = [
        Severity::Emergency,
        Severity::Critical,
        Severity::Major,
        Severity::Minor,
        Severity::Info,
    ];

    /// The value in the JSON (and of the filter editor's options).
    pub fn id(self) -> &'static str {
        match self {
            Severity::Emergency => "emergency",
            Severity::Critical => "critical",
            Severity::Major => "major",
            Severity::Minor => "minor",
            Severity::Info => "info",
        }
    }

    pub fn label(self, german: bool) -> &'static str {
        match (self, german) {
            (Severity::Emergency, false) => "Emergency",
            (Severity::Emergency, true) => "Notfall",
            (Severity::Critical, false) => "Critical",
            (Severity::Critical, true) => "Kritisch",
            (Severity::Major, false) => "Major",
            (Severity::Major, true) => "Hoch",
            (Severity::Minor, false) => "Minor",
            (Severity::Minor, true) => "Gering",
            (Severity::Info, _) => "Info",
        }
    }

    /// The level as a number, 1 (info) to 5 (emergency): shown in the badge of a list item.
    pub fn number(self) -> u8 {
        self as u8 + 1
    }

    /// Critical or worse: a notice when new, red in the header.
    pub fn urgent(self) -> bool {
        self >= Severity::Critical
    }
}

/// The alarms of the server's answer `body`. Alarms without an id or with one that is too long,
/// and a second alarm with the same id, are left out: the id names the alarm in the list's
/// events and updates, so it must be unique.
pub fn parse(body: &str) -> Result<Vec<Alarm>, String> {
    let wire: Wire = serde_json::from_str(body).map_err(|error| error.to_string())?;
    let mut seen = std::collections::BTreeSet::new();
    Ok(wire
        .alarms
        .into_iter()
        .filter(|alarm| {
            !alarm.id.is_empty() && alarm.id.len() <= MAX_ID && seen.insert(alarm.id.clone())
        })
        .collect())
}

/// What the plugin keeps of the last fetch in its store (key [`crate::CACHE`]): the sidebar
/// opens from it at once, without asking the server.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cache {
    /// When the alarms were fetched (Unix milliseconds; 0: never).
    pub fetched_ms: u64,
    /// Why the last fetch failed (the alarms are then those of the fetch before).
    #[serde(default)]
    pub error: Option<String>,
    pub alarms: Vec<Alarm>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_reads_into_alarms_and_bad_ids_are_left_out() {
        let body = r#"{"total": 4, "alarms": [
            {"id": "a-1", "host": "db-1.example.com", "severity": "CRITICAL", "source": "disk",
             "text": "Disk full", "since": 1767225600, "extra": [1, 2]},
            {"id": "a-2", "host": "web-1.example.com", "severity": "something new"},
            {"id": "a-1", "host": "twice.example.com"},
            {"id": "", "host": "no-id.example.com"}
        ]}"#;
        let alarms = parse(body).unwrap();
        assert_eq!(alarms.len(), 2);
        assert_eq!(alarms[0].severity, Severity::Critical);
        assert_eq!(alarms[0].since, 1_767_225_600);
        assert_eq!(alarms[1].severity, Severity::Info);
        assert!(parse("{\"alarms\": 3}").is_err());
    }

    #[test]
    fn the_fixture_of_the_readme_reads() {
        let alarms = parse(include_str!("../fixtures/alarms.json")).unwrap();
        assert_eq!(alarms.len(), 40);
        let count = |level| alarms.iter().filter(|a| a.severity == level).count();
        assert_eq!(
            Severity::ALL.map(count),
            [1, 3, 9, 12, 15],
            "emergency to info"
        );
        assert_eq!(alarms[0].escalated_to, "ops-night on call");
        assert_eq!(alarms[2].state, "", "open");
        assert_eq!(
            (Severity::Emergency.number(), Severity::Info.number()),
            (5, 1)
        );
    }
}
