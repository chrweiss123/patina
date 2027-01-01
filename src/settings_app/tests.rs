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

#[test]
fn a_named_pipe_in_place_of_the_settings_file_does_not_stop_the_read() {
    use super::file::Read_;
    let dir = crate::test_dir::TempDir::new();
    let path = dir.0.join("settings.toml");
    let c_path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    // SAFETY: `c_path` is a valid NUL-terminated path that outlives the call.
    let made = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
    assert_eq!(made, 0);
    let (send, receive) = std::sync::mpsc::channel();
    // A blocked open would never answer: the thread is left behind and the test fails.
    std::thread::spawn(move || {
        let _ = send.send(matches!(file::read(&path), Some(Read_::Unusable(_))));
    });
    assert_eq!(
        receive.recv_timeout(std::time::Duration::from_secs(30)),
        Ok(true)
    );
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
    fn every_setting_is_reachable_from_the_navigation_and_by_search() {
        use crate::settings_ui::Section;
        let schema = core_schema();
        for row in super::super::table::ROWS {
            // The page of the row is in a group of the navigation.
            assert!(
                Section::ALL
                    .iter()
                    .any(|section| section.pages().contains(&row.page)),
                "{}: page {:?} is in no group",
                row.key,
                row.page
            );
            assert!(schema.item(row.key).is_some(), "{}", row.key);
            // The search leads to it (rows that need a condition are hidden without it).
            if row.when.is_none() {
                assert!(
                    hits(row.key).iter().any(|(page, _)| *page == row.page),
                    "{} is not found by its key on {:?}",
                    row.key,
                    row.page
                );
            }
        }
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
            !help.contains("restart") && !help.contains("next start"),
            "{}: the help says it twice",
            row.key
        );
    }
}

/// Texts with quotes, backslashes, `#`, `=`, brackets and non-ASCII characters in every text and
/// list setting: what the settings keep comes back from `settings.toml` unchanged and unreported.
#[test]
fn hostile_texts_survive_the_settings_file() {
    use super::file::{overlay, text_for, Read_};
    let nasty = [
        "",
        "a\"b",
        "back\\slash",
        "tab\there",
        "ä日本語🙂",
        "#hash",
        "a = b",
        "[x]",
        "'single'",
        "a,b",
        "~/x",
        "line # not comment",
        "\"",
        "\\",
        "\\\"",
        "[[x]]",
        "a]b",
        "key=val",
    ];
    let long = "x".repeat(300);
    let schema = core_schema();
    let mut bad = Vec::new();
    for item in schema.items() {
        let candidates: Vec<Value> = match &item.kind {
            Kind::Text { .. } | Kind::Path => nasty
                .iter()
                .copied()
                .chain([long.as_str()])
                .map(|t| Value::Text(t.to_owned()))
                .collect(),
            Kind::List(inner) if matches!(**inner, Kind::Text { .. } | Kind::Path) => nasty
                .iter()
                .filter(|t| !t.is_empty())
                .map(|t| {
                    Value::List(vec![
                        Value::Text((*t).to_owned()),
                        Value::Text(format!("{t}2")),
                    ])
                })
                .collect(),
            _ => continue,
        };
        for value in candidates {
            let Ok(value) = item.kind.validate(&value) else {
                continue;
            };
            // The settings may normalise (trim, drop unknown names); the file must keep what they kept.
            let settings = apply(&Settings::default(), [(item.key.as_str(), &value)]);
            let kept = plain_values(&settings)[&item.key].clone();
            let text = text_for(&settings, None);
            let report = overlay(
                config::LoadReport::default(),
                &Settings::default(),
                Read_::Text(text.clone()),
            );
            let back = plain_values(&report.settings)[&item.key].clone();
            if back != kept || !report.notices.is_empty() {
                bad.push(format!(
                    "{}: {kept:?} -> {back:?} {:?}\n{text}",
                    item.key, report.notices
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_text_typed_into_a_plugin_setting_is_handed_on_when_typing_pauses() {
    use super::items::{intern, Msg, Out, State};
    use std::time::{Duration, Instant};
    let mut schema = core_schema();
    let section = patina_settings::Section::new("plugin.demo", "plugin.demo", "demo-title", 900)
        .item(patina_settings::Item::new(
            "plugin.demo.url",
            "demo-url",
            Kind::Text {
                secret: false,
                multiline: false,
            },
            Value::Text(String::new()),
        ));
    schema.add_section(section).unwrap();
    let base = Settings::default();
    let mut values = plain_values(&base);
    values.insert("plugin.demo.url".to_owned(), Value::Text(String::new()));
    let key = intern("plugin.demo.url").unwrap();
    let mut state = State::default();
    assert!(state
        .update(
            Msg::Text(key, "https://x.example".to_owned()),
            &schema,
            &base,
            &values
        )
        .is_none());
    let later = Instant::now() + Duration::from_secs(10);
    let out = state.update(Msg::Tick(later), &schema, &base, &values);
    assert_eq!(
        out,
        Some(Out::Extra(vec![(
            "plugin.demo.url".to_owned(),
            Value::Text("https://x.example".to_owned())
        )]))
    );
}

mod protected_file {
    use super::*;
    use crate::config::{Backups, Saved};
    use crate::test_dir::TempDir;

    fn save(dir: &TempDir, settings: &Settings, backups: &mut Backups) -> Saved {
        config::save(&dir.0.join("config.toml"), settings, backups).expect("saved")
    }

    #[test]
    fn a_hand_written_settings_file_is_backed_up_before_it_is_rewritten() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.toml");
        let backup = dir.0.join("settings.toml.bak");
        let mine = "# my own notes\n[hosts]\nper_tab = 31\nthis is not a setting\n";
        std::fs::write(&path, mine).unwrap();
        let mut settings = Settings::default();
        settings.extras.visual_bell = true;
        let mut backups = Backups::default();
        let saved = save(&dir, &settings, &mut backups);
        assert_eq!(saved, Saved::BackedUp(backup.clone()));
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), mine);
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("visual_bell = true"));
        // The file is Patina's own now: another save needs no backup and keeps the first one.
        settings.hosts.per_tab = 30;
        assert_eq!(save(&dir, &settings, &mut backups), Saved::Written);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), mine);
    }

    #[test]
    fn a_value_3_1_no_longer_allows_is_noticed_and_backed_up_not_lost() {
        // 3.0 allowed 720 minutes of idle time before the vault locks, 3.1 allows 240.
        let dir = TempDir::new();
        let path = dir.0.join("settings.toml");
        let old = "[secrets]\nlock_after_minutes = 360\n";
        std::fs::write(&path, old).unwrap();
        let loaded = config::load_from(&dir.0.join("config.toml"));
        assert_eq!(loaded.settings.secrets.lock_after_minutes, 15);
        assert!(
            loaded
                .notices
                .iter()
                .any(|n| n.contains("lock_after_minutes")),
            "{:?}",
            loaded.notices
        );
        let mut backups = Backups::default();
        let saved = save(&dir, &loaded.settings, &mut backups);
        assert_eq!(saved, Saved::BackedUp(dir.0.join("settings.toml.bak")));
        assert_eq!(
            std::fs::read_to_string(dir.0.join("settings.toml.bak")).unwrap(),
            old
        );
        assert!(!std::fs::read_to_string(&path).unwrap().contains("360"));
        // The file is Patina's own now: the next save needs no backup.
        assert_eq!(save(&dir, &loaded.settings, &mut backups), Saved::Written);
    }

    #[test]
    fn a_choice_the_schema_does_not_know_is_backed_up_not_lost() {
        let dir = TempDir::new();
        let old = "[terminal]\ncursor_shape = \"hollow\"\n";
        std::fs::write(dir.0.join("settings.toml"), old).unwrap();
        let saved = save(&dir, &Settings::default(), &mut Backups::default());
        assert!(matches!(saved, Saved::BackedUp(_)), "{saved:?}");
        assert_eq!(
            std::fs::read_to_string(dir.0.join("settings.toml.bak")).unwrap(),
            old
        );
    }

    #[test]
    fn a_settings_file_that_is_no_text_is_backed_up_not_lost() {
        let dir = TempDir::new();
        let bytes = b"[hosts]\nper_tab = 31 # caf\xe9\n".to_vec();
        std::fs::write(dir.0.join("settings.toml"), &bytes).unwrap();
        let saved = save(&dir, &Settings::default(), &mut Backups::default());
        assert!(matches!(saved, Saved::BackedUp(_)), "{saved:?}");
        assert_eq!(
            std::fs::read(dir.0.join("settings.toml.bak")).unwrap(),
            bytes
        );
    }

    /// The copy of a file Patina could not take in holds the first state: starting again (new
    /// `Backups`) and saving once more never replaces it with what the first save wrote.
    #[test]
    fn a_second_start_never_replaces_the_first_backup() {
        let hostile: &[(&str, &str)] = &[
            ("settings.toml", "\u{feff}[hosts]\r\nper_tab = 31 # mine\r\n"),
            ("settings.toml", "[future]\na = 1\na = 2\n[future]\nb = \"x # y\"\n"),
            ("settings.toml", "[hosts]\nper_tab = 31\nper_tab = 32\n[secrets]\nlock_after_minutes = 99999\n"),
            ("settings.toml", "key = \"\"\"multi\nline\"\"\"\n[hosts]\nper_tab = [\n"),
            ("settings.toml", "[secrets]\nlock_after_minutes = 1e400\nbackup_dir = \"../x\"\nquick_unlock = \"tpm2\"\n"),
            ("config.toml", "# hello\n[general]\nlanguage = \"de\"\nlanguage = \"en\"\n[agent]\nreach = 7\nplugins = [\"a\", 3]\n"),
            ("config.toml", "[[profile]]\nname = \"a\"\n[[profile]]\nname = \"a\"\n[nonsense\n"),
            ("config.toml", "[secrets]\nbackup_dir = \"/x\" # note\nmax_unlocked_hours = nan\nlock_after_minutes = -5\n"),
        ];
        for (n, (name, original)) in hostile.iter().enumerate() {
            let dir = TempDir::new();
            let file = dir.0.join(name);
            let backup = dir.0.join(format!("{name}.bak"));
            std::fs::write(&file, original).unwrap();
            let config = dir.0.join("config.toml");
            // First start: load, change a setting, save.
            let mut settings = config::load_from(&config).settings;
            settings.hosts.per_tab = 20;
            config::save(&config, &settings, &mut Backups::default()).expect("saved");
            // Second start: the file is Patina's own now; a save must keep the first copy.
            let mut settings = config::load_from(&config).settings;
            settings.hosts.per_tab = 21;
            config::save(&config, &settings, &mut Backups::default()).expect("saved again");
            let kept = std::fs::read(&backup);
            // A file that needed no copy has none; one that did still has its first text.
            assert!(
                kept.as_ref().map_or(true, |b| b == original.as_bytes()),
                "{n} {name}: {kept:?}"
            );
        }
    }

    #[test]
    fn a_file_patina_wrote_or_a_missing_one_needs_no_backup() {
        let dir = TempDir::new();
        let mut settings = Settings::default();
        settings.hosts.per_tab = 30;
        let mut backups = Backups::default();
        assert_eq!(save(&dir, &settings, &mut backups), Saved::Written);
        settings.extras.visual_bell = true;
        assert_eq!(save(&dir, &settings, &mut backups), Saved::Written);
        // Keys it does not know, and a value of the wrong type, are no reason for a copy.
        std::fs::write(
            dir.0.join("settings.toml"),
            "[future]\nthing = 3\n[hosts]\nper_tab = \"many\"\n",
        )
        .unwrap();
        assert_eq!(save(&dir, &settings, &mut backups), Saved::Written);
        assert!(!dir.0.join("settings.toml.bak").exists());
    }
}

#[test]
fn the_own_redaction_patterns_stay_with_the_case_module_off() {
    let all: Vec<&str> = crate::commands_facts::MODULES.to_vec();
    let without_case: Vec<&str> = all.iter().copied().filter(|m| *m != "case").collect();
    let schema = core_schema_for(&crate::commands_facts::ModuleSet::of(without_case));
    assert!(schema.item("recording.redact_patterns").is_some());
    // What only the evidence log uses goes with the module.
    assert!(schema.item("recording.redact").is_none());
    assert!(schema.item("recording.folder").is_none());
}
