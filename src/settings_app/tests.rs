// SPDX-License-Identifier: GPL-3.0-or-later
use super::file;
use super::table::{K, ROWS};
use super::*;
use crate::config::{self, Settings};
use patina_settings::{Kind, Store, Value};

#[test]
fn the_core_schema_is_valid_and_has_every_row() {
    let schema = core_schema();
    assert_eq!(schema.items().count(), ROWS.len());
    for row in ROWS {
        assert!(schema.item(row.key).is_some(), "{}", row.key);
    }
}

#[test]
fn defaults_are_those_of_the_settings_and_a_fresh_store_writes_nothing() {
    let schema = core_schema();
    let store = Store::new(&schema);
    assert_eq!(store.to_toml().trim(), "");
    let defaults = plain_values(&Settings::default());
    for item in schema.items() {
        assert_eq!(&item.default, &defaults[&item.key], "{}", item.key);
    }
    // The defaults put back into the settings change nothing.
    let back = apply(
        &Settings::default(),
        defaults.iter().map(|(k, v)| (k.as_str(), v)),
    );
    assert_eq!(back, Settings::default());
}

#[test]
fn every_plain_key_of_the_config_file_is_in_the_table_or_kept_there_on_purpose() {
    // Kept in config.toml: not plain values, or state of the window and of other pages.
    let kept = [
        "version",
        "general.settings_width",
        "general.settings_height",
        "general.settings_x",
        "general.settings_y",
    ];
    let text = config::serialize(&Settings::default());
    for (key, _) in config::entries(&text) {
        assert!(
            is_plain(&key) || kept.contains(&key.as_str()),
            "{key} is neither in the settings table nor kept on purpose"
        );
    }
}

#[test]
fn the_bounds_fit_what_the_settings_accept() {
    let schema = core_schema();
    for row in ROWS {
        let item = schema.item(row.key).unwrap();
        let ends: Vec<Value> = match &item.kind {
            Kind::Int { min, max, .. } => vec![Value::Int(*min), Value::Int(*max)],
            Kind::Float { min, max, .. } => vec![Value::Float(*min), Value::Float(*max)],
            Kind::Choice(list) => list.iter().map(|c| Value::Text(c.value.clone())).collect(),
            _ => continue,
        };
        for value in ends {
            // 0 for "agent_quiet_secs" and "keep_days" is a value of its own; the others are
            // the first and last value the setting keeps.
            let settings = apply(&Settings::default(), [(row.key, &value)]);
            assert_eq!(
                &plain_values(&settings)[row.key],
                &value,
                "{} does not keep {value:?}",
                row.key
            );
        }
    }
}

#[test]
fn sets_and_lists_round_trip() {
    let schema = core_schema();
    let mut settings = Settings::default();
    let redact = Value::List(vec![Value::Text("ip".into()), Value::Text("host".into())]);
    settings = apply(&settings, [("recording.redact", &redact)]);
    assert_eq!(plain_values(&settings)["recording.redact"], redact);
    schema
        .item("recording.redact")
        .unwrap()
        .kind
        .validate(&redact)
        .unwrap();
    let mut store = Store::new(&schema);
    store.set(&schema, "recording.redact", redact).unwrap();
    assert!(store.to_toml().contains("[recording]"));
}

#[test]
fn every_text_of_the_table_is_translated() {
    use crate::i18n::tests::has_german;
    let mut missing: Vec<&str> = titles::english_texts()
        .filter(|t| !has_german(t) && !(t.len() == 1 || matches!(*t, "English" | "Deutsch" | "UTC" | "CPU" | "RAM" | "VPN")))
        .collect();
    missing.sort_unstable();
    missing.dedup();
    assert!(missing.is_empty(), "no German for: {missing:#?}");
    let _ = (K::Bool,);
}

#[test]
fn a_settings_file_is_laid_over_the_settings_and_bad_values_keep_the_current_one() {
    use super::file::{overlay, Read_};
    let mut current = Settings::default();
    current.appearance.font_size = 20.0;
    let text = "[appearance]\nfont_size = 22\n[terminal]\nscrollback_lines = 123\n[general]\ncheck_updates = false\nanimations = 5\n";
    let report = overlay(
        config::LoadReport::default(),
        &current,
        Read_::Text(text.into()),
    );
    assert_eq!(report.settings.appearance.font_size, 22.0);
    assert_eq!(report.settings.terminal.scrollback_lines, 123);
    assert!(!report.settings.general.check_updates);
    // `animations = 5` is no bool: the current value (the default here) stays, and it is said.
    assert!(report.settings.general.animations);
    assert_eq!(report.notices.len(), 1, "{:?}", report.notices);
}

#[test]
fn the_file_holds_only_changed_values_keeps_unknown_keys_and_round_trips() {
    use super::file;
    let mut settings = Settings::default();
    assert_eq!(file::text_for(&settings, None).trim(), "");
    settings.extras.visual_bell = true;
    settings.hosts.per_tab = 30;
    let text = file::text_for(&settings, Some("[future]\nthing = 3\n[plugin.alarm]\nlimit = 9\n"));
    assert!(text.contains("visual_bell = true") && text.contains("per_tab = 30"), "{text}");
    assert!(text.contains("thing = 3") && text.contains("limit = 9"), "unknown keys stay: {text}");
    assert!(!text.contains("animations"), "defaults are not written: {text}");
    let back = file::overlay(
        config::LoadReport::default(),
        &Settings::default(),
        file::Read_::Text(text),
    );
    assert_eq!(back.settings.hosts.per_tab, 30);
    assert!(back.settings.extras.visual_bell);
    // The unknown `[future]` key is reported, the plugin value is not.
    assert_eq!(back.notices.len(), 1, "{:?}", back.notices);
}

#[test]
fn the_config_text_has_no_plain_values_and_no_empty_tables() {
    let text = file::without_plain(&config::serialize(&Settings::default()));
    for (key, _) in config::entries(&text) {
        assert!(!is_plain(&key), "{key}");
    }
    assert!(!text.contains("[extras]") && !text.contains("[broadcast]"), "{text}");
    assert!(text.contains("version = 1"));
}

#[test]
fn a_file_of_garbage_is_unusable_and_a_big_one_is_refused() {
    use super::file::{overlay, Read_};
    let mut current = Settings::default();
    current.hosts.per_tab = 7;
    let report = overlay(
        config::LoadReport::default(),
        &current,
        Read_::Text("[[[\n???\n".into()),
    );
    assert_eq!(report.settings.hosts.per_tab, 7);
    assert_eq!(report.notices.len(), 1);
    let dir = crate::test_dir::TempDir::new();
    let path = dir.0.join("settings.toml");
    std::fs::write(&path, vec![b'#'; patina_settings::MAX_INPUT + 1]).unwrap();
    assert!(matches!(file::read(&path), Some(Read_::Unusable(_))));
}
