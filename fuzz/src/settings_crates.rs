// SPDX-License-Identifier: GPL-3.0-or-later
//! The parsers of the pure crates of Patina 3.0 (`crates/`).
//!
//! `settings_file`: the settings file over a schema with every kind. Reading never fails and
//! stays within its limits; what is written reads back without problems (unknown keys are
//! kept and reported again) and writes the same text.
//!
//! `ssh_config`: the text of an ssh configuration. Every host passes the checks that keep it
//! safe as an argument of ssh, the keys are unique valid ids, the limits hold, and the
//! inventory built from it answers its queries.

use patina_inventory::{Inventory, Source, MAX_HOSTS, MAX_INCLUDES, MAX_ISSUES};
use patina_settings::{Choice, IssueKind, Item, Kind, Schema, Section, Store, Value};
use std::collections::HashSet;

fn schema() -> Schema {
    let text = Kind::Text {
        secret: false,
        multiline: true,
    };
    Schema::builder()
        .section(
            Section::new("a", "a", "a", 0)
                .item(Item::new("a.flag", "t", Kind::Bool, Value::Bool(true)))
                .item(Item::new(
                    "a.size",
                    "t",
                    Kind::Int {
                        min: -5,
                        max: 500,
                        step: 1,
                    },
                    Value::Int(14),
                ))
                .item(Item::new(
                    "a.scale",
                    "t",
                    Kind::Float {
                        min: -1e9,
                        max: 1e9,
                        step: 0.5,
                    },
                    Value::Float(1.0),
                ))
                .item(Item::new(
                    "a.name",
                    "t",
                    text.clone(),
                    Value::Text(String::new()),
                ))
                .item(Item::new(
                    "a.mode",
                    "t",
                    Kind::Choice(vec![Choice::new("x", "x"), Choice::new("y", "y")]),
                    Value::Text("x".into()),
                ))
                .item(Item::new(
                    "a.list",
                    "t",
                    Kind::List(Box::new(Kind::List(Box::new(Kind::Int {
                        min: 0,
                        max: 9,
                        step: 1,
                    })))),
                    Value::List(vec![]),
                ))
                .item(Item::new(
                    "a.color",
                    "t",
                    Kind::Color,
                    Value::Text("accent".into()),
                ))
                .item(Item::new(
                    "a.chord",
                    "t",
                    Kind::Chord,
                    Value::Text(String::new()),
                ))
                .item(Item::new(
                    "a.path",
                    "t",
                    Kind::Path,
                    Value::Text(String::new()),
                ))
                .item(Item::new(
                    "a.secret",
                    "t",
                    Kind::Text {
                        secret: true,
                        multiline: false,
                    },
                    Value::Text(String::new()),
                ))
                .item(Item::new(
                    "b.custom",
                    "t",
                    Kind::Custom(patina_ids::ViewId("a.view".into())),
                    Value::List(vec![]),
                )),
        )
        .build()
        .expect("the fuzz schema is valid")
}

pub fn settings_file(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let schema = schema();
    let (store, issues) = Store::from_toml(&schema, text);
    assert!(issues.len() <= patina_settings::MAX_ISSUES + 1);
    if text.len() > patina_settings::MAX_INPUT {
        assert!(issues.iter().any(|i| i.kind == IssueKind::TooLarge));
    }
    assert_eq!(store.get_text("a.secret"), "");
    let written = store.to_toml();
    let (again, issues) = Store::from_toml(&schema, &written);
    for issue in &issues {
        assert!(
            // Many kept unknown keys are many problems: the reader says so once.
            matches!(issue.kind, IssueKind::UnknownKey | IssueKind::TooMany),
            "what is written must read back: {issue} in {written:?}"
        );
    }
    assert_eq!(again.to_toml(), written);
    for item in schema.items() {
        assert_eq!(store.get(&item.key), again.get(&item.key), "{}", item.key);
        // What the store holds passes its kind.
        assert!(
            item.kind.validate(store.get(&item.key)).is_ok(),
            "{}",
            item.key
        );
    }
}

pub fn ssh_config(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let config = Inventory::parse_ssh_config(text, "config");
    assert!(config.issues.len() <= MAX_ISSUES + 1);
    assert!(config.hosts.len() <= MAX_HOSTS && config.includes.len() <= MAX_INCLUDES);
    let mut keys = HashSet::new();
    let mut names = HashSet::new();
    for host in &config.hosts {
        assert_eq!(host.validate(), Ok(()), "{host:?}");
        assert!(keys.insert(host.key.0.clone()), "key twice: {}", host.key);
        assert!(names.insert(host.name.clone()), "name twice: {}", host.name);
        assert!(!host.name.contains(['*', '?', '!']));
        assert!(!host.name.starts_with('-') && !host.hostname.starts_with('-'));
    }
    for issue in &config.issues {
        assert!(!issue.to_string().chars().any(char::is_control));
    }
    let mut inventory = Inventory::new();
    let source = Source::SshConfig {
        file: "config".into(),
        line: 0,
    };
    assert!(inventory
        .replace_source(&source, config.hosts.clone())
        .is_empty());
    assert_eq!(inventory.len(), config.hosts.len());
    // Queries made of the file's own words.
    let query: String = text.chars().take(40).collect();
    for host in inventory.find(&query) {
        assert!(inventory.get(&host.key).is_some());
    }
    for host in inventory.matching(&query) {
        assert!(inventory.get(&host.key).is_some());
    }
    for host in &config.hosts {
        assert!(
            inventory
                .matching(&host.name)
                .iter()
                .any(|h| h.key == host.key)
                || host.name.len() > 256
        );
        for block in config.matching_patterns(&host.name) {
            assert!(block.applies_to(&host.name));
        }
    }
    // Including the same text again changes nothing.
    let mut twice = config.clone();
    twice.extend(Inventory::parse_ssh_config(text, "config"));
    assert_eq!(twice.hosts.len(), config.hosts.len());
}
