// SPDX-License-Identifier: GPL-3.0-or-later
//! The upgrade from 1.0: testdata/upgrade/1.0.1/ holds a config folder and a data folder as
//! Patina 1.0.1 wrote them (its writers produced every file; see the README there). This version
//! reads all of it without a notice, keeps every value, needs no migration, and its plugins and
//! keyring entries work as before.

use std::fs;
use std::path::{Path, PathBuf};

use super::tests::save_side_file;
use super::*;
use crate::test_dir::TempDir;

/// The 1.0.1 folders, copied into a temporary home: (config folder `<config home>/patina`, data
/// folder).
fn copied(temp: &TempDir) -> (PathBuf, PathBuf) {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).unwrap();
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/upgrade/1.0.1");
    let (config, data) = (temp.0.join("config/patina"), temp.0.join("data"));
    copy(&root.join("config"), &config);
    copy(&root.join("data"), &data);
    (config, data)
}

#[test]
fn the_settings_of_1_0_1_load_cleanly_and_keep_every_value() {
    let temp = TempDir::new();
    let (config_dir, _) = copied(&temp);
    let path = config_dir.join("config.toml");
    let old = fs::read_to_string(&path).unwrap();
    let report = config::load_from(&path);
    assert!(report.notices.is_empty(), "{:?}", report.notices);
    assert_eq!(needs_migration(Kind::Config, &old), None);

    // Every setting of the old file is written again with the same value (new settings may
    // come along); also the shortcut of an action this version does not know.
    let written = config::serialize(&report.settings);
    let mut new = config::entries(&written);
    for (name, value) in config::entries(&old) {
        let at = new
            .iter()
            .position(|(known, kept)| *known == name && *kept == value)
            .unwrap_or_else(|| panic!("{name} = {value:?} is lost:\n{written}"));
        new.remove(at);
    }

    // Saved without a backup; the next load and save change nothing.
    let saved = config::save(&path, &report.settings, &mut config::Backups::default());
    assert_eq!(saved.unwrap(), config::Saved::Written);
    assert!(!config::backup_path(&path).exists());
    let again = config::load_from(&path);
    assert!(again.notices.is_empty(), "{:?}", again.notices);
    assert_eq!(again.settings, report.settings);
    config::save(&path, &again.settings, &mut config::Backups::default()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), written);
}

#[test]
fn the_lists_of_1_0_1_load_cleanly_and_are_written_back_unchanged() {
    let temp = TempDir::new();
    let (config_dir, _) = copied(&temp);
    for kind in [
        Kind::Hosts,
        Kind::Snippets,
        Kind::Layouts,
        Kind::Rules,
        Kind::Tunnels,
    ] {
        let path = config_dir.join(spec(kind).file);
        let old = fs::read_to_string(&path).unwrap();
        assert_eq!(needs_migration(kind, &old), None, "{kind:?}");
        let notices = match kind {
            Kind::Hosts => crate::hosts::lists::load_file(&path)
                .map(|_| Vec::new())
                .unwrap_or_else(|error| vec![error]),
            Kind::Snippets => match crate::snippets::reload_from(&path) {
                crate::snippets::Reload::Loaded(loaded) => loaded.notices,
                other => panic!("{other:?}"),
            },
            Kind::Layouts => match crate::layouts::reload_from(&path) {
                crate::layouts::Reload::Loaded(loaded) => loaded.notices,
                other => panic!("{other:?}"),
            },
            Kind::Rules => match crate::rules::file::reload_from(&path) {
                crate::rules::file::Reload::Loaded(loaded) => loaded.notices,
                other => panic!("{other:?}"),
            },
            _ => match crate::tunnels::file::reload_from(&path) {
                crate::tunnels::file::Reload::Loaded(loaded) => loaded.notices,
                other => panic!("{other:?}"),
            },
        };
        assert!(notices.is_empty(), "{kind:?}: {notices:?}");
        // Saved again: the same bytes, no notice, no backup of any kind.
        let (notice, text) = save_side_file(kind, &path, &old);
        assert_eq!(notice, None, "{kind:?}");
        assert_eq!(text, old, "{kind:?}");
        assert!(!config::backup_path(&path).exists(), "{kind:?}");
        assert!(!migration_backup_path(&path, 1, 1).exists(), "{kind:?}");
    }

    let path = config_dir.join("broadcast-selections.json");
    let old = fs::read_to_string(&path).unwrap();
    let (store, notices) = crate::broadcast_saved::Store::open(Some(path));
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(store.list.len(), 3);
    assert_eq!(crate::broadcast_saved::serialize(&store.list), old);

    let old = fs::read_to_string(config_dir.join("plugin-repos.toml")).unwrap();
    let repos = crate::plugin::repo::parse_repo_file(&old);
    assert_eq!(repos.repos.len(), 2);
    assert_eq!(crate::plugin::repo::serialize_repo_file(&repos), old);
}

/// The plugins of 1.0.1: `alarm-feed` (API 2, unsigned, with network, a token, a secret settings
/// field and settings values) and `demo` (API 1, signed).
#[test]
fn the_plugins_of_1_0_1_are_listed_granted_and_loaded_as_before() {
    use crate::plugin::{install, settings, Right};
    let temp = TempDir::new();
    let (config_dir, data) = copied(&temp);
    let (installed, problems) = install::list(&data);
    assert!(problems.is_empty(), "{problems:?}");
    let names: Vec<&str> = installed.iter().map(|plugin| plugin.name()).collect();
    assert_eq!(names, ["alarm-feed", "demo"]);

    let feed = &installed[0];
    assert_eq!(feed.manifest.api, 2);
    assert!(feed.grants.enabled);
    assert_eq!(
        feed.grants.rights,
        [Right::Network, Right::ChannelPublish]
            .into_iter()
            .collect()
    );
    assert_eq!(
        feed.grants.hosts,
        ["alarms.example.com".to_owned()].into_iter().collect()
    );
    assert_eq!(feed.grants.installed, 1_766_500_000);
    assert_eq!(feed.key, None);
    let demo = &installed[1];
    assert_eq!(demo.manifest.api, 1);
    assert!(demo.grants.enabled && demo.grants.rights.is_empty());
    assert!(demo.key.is_some());
    // The choices are written back as they were.
    for plugin in &installed {
        let path = plugin.dir.join("grants.toml");
        let old = fs::read_to_string(&path).unwrap();
        assert_eq!(needs_migration(Kind::Grants, &old), None);
        install::save_grants(plugin).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), old, "{}", plugin.name());
    }

    // The settings values: read without a problem, written back unchanged.
    let path = settings::values_path(config_dir.parent().unwrap(), "alarm-feed");
    let old = fs::read_to_string(&path).unwrap();
    let loaded = settings::load(&path, &feed.manifest.settings);
    assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
    assert_eq!(
        loaded.values.0.get("severity"),
        Some(&settings::Value::Choice("major".into()))
    );
    assert_eq!(
        settings::serialize_values("alarm-feed", &loaded.values),
        old
    );

    // Both modules pass the checks before loading (the signed one with the remembered key), and
    // the API 2 module runs in this version's runtime.
    let keys = install::read_keys(&data).unwrap();
    let wasm = install::load_wasm(feed, &keys).unwrap();
    install::load_wasm(demo, &keys).unwrap();
    let runtime = crate::plugin_rt::Runtime::start().unwrap();
    let timeout = std::time::Duration::from_secs(30);
    runtime
        .load_with("alarm-feed", wasm, timeout, feed.manifest.api, None)
        .unwrap();
    let answer =
        crate::plugin::Caller::call(&runtime, "alarm-feed", b"{}".to_vec(), timeout).unwrap();
    assert_eq!(answer, b"{}");
}

/// The keyring items of 1.0.1 (the token of a plugin and of its secret settings field) are found
/// under the same names: no keyring migration.
#[test]
fn the_keyring_items_of_1_0_1_are_found_under_the_same_names() {
    use crate::plugin::secret::{self, MemoryStore, SecretStore, Token};
    let temp = TempDir::new();
    let (_, data) = copied(&temp);
    let (installed, _) = crate::plugin::install::list(&data);
    let feed = &installed[0];
    // Where 1.0.1 put them: slot `<plugin>` and `<plugin>/<field>`, key `unsigned`.
    let store = MemoryStore::default();
    for (slot, token) in [("alarm-feed", "t-main"), ("alarm-feed/api-key", "t-field")] {
        store
            .set(slot, "unsigned", "label", &Token::new(token).unwrap())
            .unwrap();
    }
    let key = secret::key_attr(feed.key.as_deref());
    let found: Vec<String> = feed
        .manifest
        .token_slots()
        .iter()
        .map(|slot| store.get(slot, &key).unwrap().unwrap().expose().to_owned())
        .collect();
    assert_eq!(found, ["t-main", "t-field"]);
}

/// `patina --check-config` (what the package upgrade job of the CI runs on these files) finds
/// nothing and writes nothing.
#[test]
fn the_check_of_the_1_0_1_folders_finds_nothing_and_writes_nothing() {
    let temp = TempDir::new();
    let (config_dir, data) = copied(&temp);
    let before = fs::read_dir(&config_dir).unwrap().count();
    let notices = crate::config_check::notices(&config_dir.join("config.toml"), Some(&data));
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(fs::read_dir(&config_dir).unwrap().count(), before);
}
