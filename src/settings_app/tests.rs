// SPDX-License-Identifier: GPL-3.0-or-later
use super::bridge::{is_plain, plain_values};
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
        .filter(|t| {
            !(has_german(t)
                || t.len() == 1
                || matches!(*t, "English" | "Deutsch" | "UTC" | "CPU" | "RAM" | "VPN"))
        })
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
    let text = file::text_for(
        &settings,
        Some("[future]\nthing = 3\n[plugin.alarm]\nlimit = 9\n"),
    );
    assert!(
        text.contains("visual_bell = true") && text.contains("per_tab = 30"),
        "{text}"
    );
    assert!(
        text.contains("thing = 3") && text.contains("limit = 9"),
        "unknown keys stay: {text}"
    );
    assert!(
        !text.contains("animations"),
        "defaults are not written: {text}"
    );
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
    assert!(
        !text.contains("[extras]") && !text.contains("[broadcast]"),
        "{text}"
    );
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

mod search_tests {
    use super::super::search::{find, Goal};
    use super::super::terms::Feature;
    use super::super::{core_schema, Catalog};
    use crate::settings_ui::Category;

    fn hits(query: &str) -> Vec<(Category, String)> {
        let schema = core_schema();
        find(
            &schema,
            &Catalog::default(),
            &patina_when::Context::default(),
            query,
            |_: Feature| true,
        )
        .into_iter()
        .map(|found| (found.page, found.label))
        .collect()
    }

    fn has(query: &str, label: &str) -> bool {
        hits(query).iter().any(|(_, l)| l == label)
    }

    #[test]
    fn items_are_found_by_title_key_keyword_and_the_other_language() {
        assert!(has("scrollback", "Scrollback lines"));
        assert!(has("terminal.scrollback_lines", "Scrollback lines"));
        for query in ["redact", "schwärzen", "muster"] {
            assert!(
                hits(query).iter().any(|(p, _)| *p == Category::Terminal),
                "{query}"
            );
        }
        for query in ["gpu", "graphics", "driver", "treiber", "software"] {
            assert!(has(query, "Software rendering"), "{query}");
        }
        for query in ["confirmation", "bestätigen"] {
            assert!(
                has(query, "Commands that need confirmation on live hosts"),
                "{query}"
            );
        }
        let german = crate::i18n::tr_in(crate::i18n::Lang::De, "Scrollback lines");
        let word = german
            .split_whitespace()
            .max_by_key(|w| w.chars().count())
            .unwrap();
        assert!(has(word, "Scrollback lines"), "{word}");
    }

    #[test]
    fn a_hit_leads_to_the_row_on_its_page() {
        let schema = core_schema();
        let found = find(
            &schema,
            &Catalog::default(),
            &patina_when::Context::default(),
            "blur",
            |_| true,
        );
        let blur = found
            .iter()
            .find(|f| f.label == "Blur behind the terminal")
            .expect("found");
        assert_eq!(blur.page, Category::Appearance);
        assert!(blur.advanced);
        assert_eq!(blur.goal, Goal::Row("Blur behind the terminal".into()));
    }

    #[test]
    fn items_whose_condition_is_false_are_not_found() {
        let schema = core_schema();
        let off = patina_when::Context::default();
        let found = find(&schema, &Catalog::default(), &off, "ssh panes", |_| true);
        assert!(!found.iter().any(|f| f.label == "Also in ssh panes"));
        let mut on = patina_when::Context::default();
        on.set("setting.terminal.images", patina_when::Value::Bool(true));
        let found = find(&schema, &Catalog::default(), &on, "ssh panes", |_| true);
        assert!(found.iter().any(|f| f.label == "Also in ssh panes"));
    }
}

/// A valid value other than the default, for the items a control can set to one click.
fn other_than_default(item: &patina_settings::Item) -> Option<Value> {
    match (&item.kind, &item.default) {
        (Kind::Bool, Value::Bool(b)) => Some(Value::Bool(!b)),
        (Kind::Int { min, max, .. }, Value::Int(d)) => {
            Some(Value::Int(if d == min { *max } else { *min }))
        }
        (Kind::Float { min, max, .. }, Value::Float(d)) => {
            Some(Value::Float(if d == min { *max } else { *min }))
        }
        (Kind::Choice(choices), Value::Text(d)) => choices
            .iter()
            .find(|c| &c.value != d)
            .map(|c| Value::Text(c.value.clone())),
        _ => None,
    }
}

#[test]
fn every_item_changes_exactly_its_setting() {
    use super::items::{Msg, Out, State};
    let schema = core_schema();
    let base = Settings::default();
    let values = plain_values(&base);
    let mut checked = 0;
    for item in schema.items() {
        let Some(other) = other_than_default(item) else {
            continue;
        };
        let mut state = State::default();
        let out = state.update(
            Msg::Set(super::items::intern(&item.key).unwrap(), other.clone()),
            &schema,
            &base,
            &values,
        );
        let Some(Out::Apply(next)) = out else {
            panic!(
                "{}: {other:?} was not applied: {:?}",
                item.key, state.errors
            );
        };
        let after = plain_values(&next);
        for (key, value) in &after {
            if key == &item.key {
                assert_eq!(value, &other, "{key}");
            } else {
                assert_eq!(value, &values[key], "{} changed {key}", item.key);
            }
        }
        checked += 1;
    }
    assert!(checked > 60, "{checked}");
}

#[test]
fn a_restart_row_does_not_say_it_itself() {
    // The page appends "Applies after a restart of Patina." to such a row.
    for row in ROWS.iter().filter(|row| row.restart) {
        let help = row.help.unwrap_or("").to_lowercase();
        assert!(
            !help.contains("restart"),
            "{}: the help says it twice",
            row.key
        );
    }
}
