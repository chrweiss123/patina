// SPDX-License-Identifier: MIT OR Apache-2.0
//! The filters: which alarms the user wants to see, how the editor (a form in the sidebar
//! "filters") shows them and reads them back, and the file format of export and import.
//!
//! A filter set has a lowest severity, a highest age and a list of rules. A rule looks for a
//! text in one field of the alarm (without case); the eye in the editor switches a rule on and
//! off, the invert toggle turns it into "does not contain". An alarm is shown when it passes
//! every rule that is on.

use patina_plugin_sdk::form::{Field, Form, FormEvent};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::alarms::{Alarm, Severity};
use crate::t;

/// The id of the form in the sidebar.
pub const FORM: &str = "filters";
/// The `format` of an exported file: an import checks it before it reads anything else.
const FORMAT: &str = "patina-alarm-list-filters";
/// The version of the file format; a newer one is refused instead of being half understood.
const VERSION: u32 = 1;
/// The longest age the editor takes: a year, in minutes.
const MAX_AGE_MIN: u32 = 525_600;

/// The filters the user set up (kept in the store under [`crate::FILTERS_KEY`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterSet {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub min_severity: Severity,
    /// Only alarms younger than this many minutes; 0: any age.
    #[serde(default)]
    pub max_age_min: u32,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// The eye in the editor: a rule that is off is kept but not used.
    pub enabled: bool,
    /// "does not contain" instead of "contains".
    pub invert: bool,
    pub field: Which,
    pub pattern: String,
}

/// The field of the alarm a rule looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Which {
    Host,
    Source,
    Text,
}

impl Which {
    fn of(id: &str) -> Option<Self> {
        match id {
            "host" => Some(Which::Host),
            "source" => Some(Which::Source),
            "text" => Some(Which::Text),
            _ => None,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Which::Host => "host",
            Which::Source => "source",
            Which::Text => "text",
        }
    }
}

impl FilterSet {
    /// Whether `alarm` is shown at `now` (Unix seconds).
    pub fn matches(&self, alarm: &Alarm, now: u64) -> bool {
        if alarm.severity < self.min_severity {
            return false;
        }
        // An alarm without a time is never too old: better shown than lost.
        if self.max_age_min > 0
            && alarm.since > 0
            && now.saturating_sub(alarm.since) > u64::from(self.max_age_min) * 60
        {
            return false;
        }
        self.rules
            .iter()
            .filter(|rule| rule.enabled)
            .all(|rule| rule.matches(alarm))
    }

    /// The rules that are on, and all rules.
    pub fn counts(&self) -> (usize, usize) {
        let on = self.rules.iter().filter(|rule| rule.enabled).count();
        (on, self.rules.len())
    }

    /// The editor, showing these filters.
    pub fn form(&self, german: bool) -> Form {
        let severities: Vec<(&str, &str)> = Severity::ALL
            .iter()
            .rev()
            .map(|level| (level.id(), level.label(german)))
            .collect();
        let rules: Vec<Value> = self
            .rules
            .iter()
            .map(|rule| {
                json!({"enabled": rule.enabled, "invert": rule.invert,
                       "value": {"field": rule.field.id(), "pattern": rule.pattern}})
            })
            .collect();
        Form::new(FORM)
            .submit(t(german, "Apply", "Anwenden"))
            .cancel()
            .field(
                Field::text("name", t(german, "Name", "Name"))
                    .max_length(60)
                    .value(self.name.as_str()),
            )
            .field(
                Field::select(
                    "min-severity",
                    t(german, "From severity", "Ab Schweregrad"),
                    &severities,
                )
                .value(self.min_severity.id()),
            )
            .field(
                Field::number(
                    "max-age",
                    t(german, "Younger than (minutes)", "Jünger als (Minuten)"),
                )
                .range(0.0, f64::from(MAX_AGE_MIN), 15.0)
                .hint(t(german, "0: any age", "0: jedes Alter"))
                .value(self.max_age_min),
            )
            .field(
                Field::list("rules", t(german, "Rules", "Regeln"))
                    .entry_fields(vec![
                        Field::select(
                            "field",
                            t(german, "Field", "Feld"),
                            &[
                                ("host", t(german, "Host", "Host")),
                                ("source", t(german, "Source", "Quelle")),
                                ("text", t(german, "Text", "Text")),
                            ],
                        )
                        .value("host"),
                        Field::text("pattern", t(german, "Contains", "Enthält"))
                            .placeholder("db-")
                            .required(),
                    ])
                    .toggle()
                    .invert()
                    .add_label(t(german, "Add rule", "Regel hinzufügen"))
                    .hint(t(
                        german,
                        "Eye: rule on or off. Invert: does not contain.",
                        "Auge: Regel an oder aus. Invertieren: enthält nicht.",
                    ))
                    .value(rules),
            )
    }

    /// The filters of a submitted editor. Patina checked the values against the form (types,
    /// options, ranges); what does not fit anyway falls back to the defaults.
    pub fn from_form(event: &FormEvent) -> Self {
        let rules = event
            .list("rules")
            .iter()
            .filter_map(|entry| {
                let value = entry.get("value")?;
                let rule = Rule {
                    enabled: entry["enabled"].as_bool().unwrap_or(true),
                    invert: entry["invert"].as_bool().unwrap_or(false),
                    field: Which::of(value["field"].as_str()?)?,
                    pattern: value["pattern"].as_str()?.trim().to_owned(),
                };
                (!rule.pattern.is_empty()).then_some(rule)
            })
            .collect();
        FilterSet {
            name: event.text("name").unwrap_or_default().trim().to_owned(),
            min_severity: Severity::from(event.text("min-severity").unwrap_or("info").to_owned()),
            max_age_min: event.number("max-age").map_or(0, |minutes| {
                minutes.clamp(0.0, f64::from(MAX_AGE_MIN)) as u32
            }),
            rules,
        }
    }

    /// The file an export saves.
    pub fn export(&self) -> String {
        let file = json!({"format": FORMAT, "version": VERSION, "filters": self});
        serde_json::to_string_pretty(&file).unwrap_or_default()
    }

    /// The filters of an exported file. The file comes from the user's disk: anything else than
    /// this format is refused with the reason.
    pub fn import(text: &str) -> Result<Self, String> {
        let file: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
        if file["format"] != FORMAT {
            return Err("not a filter file of alarm-list".to_owned());
        }
        if file["version"].as_u64() != Some(u64::from(VERSION)) {
            return Err("a filter file of another version".to_owned());
        }
        let mut filters: FilterSet =
            serde_json::from_value(file["filters"].clone()).map_err(|error| error.to_string())?;
        filters.rules.retain(|rule| !rule.pattern.trim().is_empty());
        filters.max_age_min = filters.max_age_min.min(MAX_AGE_MIN);
        Ok(filters)
    }
}

impl Rule {
    /// The rule as a chip of the sidebar: "Host: db-", "Source: not backup".
    pub fn label(&self, german: bool) -> String {
        let field = match self.field {
            Which::Host => t(german, "Host", "Host"),
            Which::Source => t(german, "Source", "Quelle"),
            Which::Text => t(german, "Text", "Text"),
        };
        if self.invert {
            format!("{field}: {} {}", t(german, "not", "nicht"), self.pattern)
        } else {
            format!("{field}: {}", self.pattern)
        }
    }

    fn matches(&self, alarm: &Alarm) -> bool {
        let field = match self.field {
            Which::Host => &alarm.host,
            Which::Source => &alarm.source,
            Which::Text => &alarm.text,
        };
        let hit = field.to_lowercase().contains(&self.pattern.to_lowercase());
        hit != self.invert
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alarm(host: &str, severity: Severity, source: &str, since: u64) -> Alarm {
        Alarm {
            id: host.to_owned(),
            host: host.to_owned(),
            severity,
            source: source.to_owned(),
            text: format!("{source} on {host}"),
            since,
            ..Alarm::default()
        }
    }

    fn rule(enabled: bool, invert: bool, field: Which, pattern: &str) -> Rule {
        Rule {
            enabled,
            invert,
            field,
            pattern: pattern.to_owned(),
        }
    }

    #[test]
    fn severity_age_and_rules_decide() {
        let now = 1_000_000;
        let db = alarm("db-1.example.com", Severity::Critical, "disk", now - 600);
        let test = alarm("test-1.example.com", Severity::Minor, "cron", now - 7200);
        let mut filters = FilterSet::default();
        assert!(filters.matches(&db, now) && filters.matches(&test, now));
        filters.min_severity = Severity::Major;
        assert!(filters.matches(&db, now) && !filters.matches(&test, now));
        filters.min_severity = Severity::Info;
        filters.max_age_min = 60;
        assert!(filters.matches(&db, now) && !filters.matches(&test, now));
        // Without a time an alarm is never too old.
        assert!(filters.matches(&alarm("x", Severity::Info, "", 0), now));
        filters.max_age_min = 0;
        // Rules: all that are on must pass; invert turns one round; case does not matter.
        filters.rules = vec![rule(true, false, Which::Host, "DB-")];
        assert!(filters.matches(&db, now) && !filters.matches(&test, now));
        filters.rules = vec![rule(true, true, Which::Host, "test")];
        assert!(filters.matches(&db, now) && !filters.matches(&test, now));
        filters.rules.push(rule(true, false, Which::Source, "cron"));
        assert!(!filters.matches(&db, now) && !filters.matches(&test, now));
        // The eye: a rule that is off is not used.
        filters.rules[1].enabled = false;
        assert!(filters.matches(&db, now));
        assert_eq!(filters.counts(), (1, 2));
        filters.rules = vec![rule(true, false, Which::Text, "disk on")];
        assert!(filters.matches(&db, now) && !filters.matches(&test, now));
    }

    #[test]
    fn the_editor_shows_the_filters_and_reads_them_back() {
        let filters = FilterSet {
            name: "Night shift".to_owned(),
            min_severity: Severity::Major,
            max_age_min: 120,
            rules: vec![
                rule(true, false, Which::Host, "db-"),
                rule(false, true, Which::Source, "backup"),
            ],
        };
        let form = filters.form(false).json();
        assert_eq!(form["id"], FORM);
        assert_eq!(form["fields"][1]["value"], "major");
        assert_eq!(form["fields"][3]["toggle"], true);
        assert_eq!(form["fields"][3]["invert"], true);
        assert_eq!(
            form["fields"][3]["value"][1],
            json!({"enabled": false, "invert": true, "value": {"field": "source", "pattern": "backup"}})
        );
        // What Patina sends back on submit: the field values by id, the list as the editor
        // shows it (plus an empty rule, which is left out).
        let mut values = serde_json::Map::new();
        for field in form["fields"].as_array().unwrap() {
            values.insert(
                field["id"].as_str().unwrap().to_owned(),
                field["value"].clone(),
            );
        }
        values["rules"].as_array_mut().unwrap().push(
            json!({"enabled": true, "invert": false, "value": {"field": "text", "pattern": " "}}),
        );
        let event = FormEvent {
            event: "form_submit".to_owned(),
            form: FORM.to_owned(),
            values,
        };
        assert_eq!(FilterSet::from_form(&event), filters);
        assert_eq!(filters.form(true).json()["fields"][3]["label"], "Regeln");
        assert_eq!(filters.rules[0].label(false), "Host: db-");
        assert_eq!(filters.rules[1].label(true), "Quelle: nicht backup");
        // The editor offers every level, info to emergency.
        assert_eq!(form["fields"][1]["options"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn export_and_import_give_the_same_filters() {
        let filters = FilterSet {
            name: "Datenbanken".to_owned(),
            min_severity: Severity::Minor,
            max_age_min: 0,
            rules: vec![rule(true, true, Which::Text, "wartung")],
        };
        let file = filters.export();
        assert!(file.contains(FORMAT));
        assert_eq!(FilterSet::import(&file).unwrap(), filters);
        assert!(FilterSet::import("{}").is_err());
        assert!(FilterSet::import("not json").is_err());
        let newer = file.replace("\"version\": 1", "\"version\": 2");
        assert_eq!(
            FilterSet::import(&newer).unwrap_err(),
            "a filter file of another version"
        );
    }
}
