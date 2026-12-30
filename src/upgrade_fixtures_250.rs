// SPDX-License-Identifier: GPL-3.0-or-later
//! The upgrade from 2.5.0 to this version: testdata/upgrade/2.5.x/ holds a config folder, a data
//! folder and a state folder as Patina 2.5.0's own writers wrote them (see
//! testdata/upgrade/README.md): the settings with a changed `[checks]` section, the host lists
//! it opts in, own check profiles, and the files of 2.4.x. This version reads all of it
//! unchanged and writes nothing back on reading. A config without the keys 2.6 added gets
//! their defaults.

use std::fs;

use super::upgrade_230::{copied, files};
use super::*;
use crate::hosts::lists;
use crate::test_dir::TempDir;

const VERSION: &str = "2.5.x";

#[test]
fn the_checks_settings_of_2_5_load_cleanly_and_keep_every_value() {
    let temp = TempDir::new();
    let (config_dir, _, _) = copied(&temp, VERSION);
    let path = config_dir.join("config.toml");
    let old = fs::read_to_string(&path).unwrap();
    // 3.0 reads no plain values of a 2.x config file (see upgrade_fixtures.rs).
    let report = config::parse(&old);
    assert!(report.notices.is_empty(), "{:?}", report.notices);
    assert_eq!(needs_migration(Kind::Config, &old), None);
    // Every setting of the old file is written again with the same value; 2.6 adds keys.
    let written = config::serialize(&report.settings);
    let mut new = config::entries(&written);
    for (name, value) in config::entries(&old) {
        let at = new
            .iter()
            .position(|(known, kept)| *known == name && *kept == value)
            .unwrap_or_else(|| panic!("{name} = {value:?} is lost:\n{written}"));
        new.remove(at);
    }
    // Every key of [checks], changed from its default.
    let checks = &report.settings.checks;
    assert_eq!(checks.hosts, "sw-*.example.net, core-gw?");
    assert_eq!(checks.lists, "edge-switches, Lab racks");
    assert_eq!(checks.interval_minutes, 15);
    assert_eq!(checks.off, ["last-reboot", "updates"]);
    assert!(!checks.enabled("updates") && checks.enabled("load"));
    // What 2.6 added is not in the file: the defaults apply, and the 2.4 settings are kept.
    assert!(!old.contains("mark_iocs"));
    assert!(!report.settings.terminal.mark_iocs);
    assert_eq!(report.settings.secrets.lock_after_minutes, 45);
    // Saved without a backup; the next save changes nothing.
    let saved = config::save(&path, &report.settings, &mut config::Backups::default());
    assert_eq!(saved.unwrap(), config::Saved::Written);
    assert!(!config::backup_path(&path).exists());
    assert_eq!(config::load_from(&path).settings, report.settings);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        crate::settings_app::file::without_plain(&written)
    );
}

/// The host lists the checks opt in are read, opt the invented hosts in and are written back
/// byte for byte.
#[test]
fn the_host_lists_of_2_5_opt_hosts_in_and_are_written_back_unchanged() {
    use crate::modules::checks::engine::opted_in;
    let temp = TempDir::new();
    let (config_dir, _, _) = copied(&temp, VERSION);
    let settings =
        config::parse(&fs::read_to_string(config_dir.join("config.toml")).unwrap()).settings;
    let path = config_dir.join("hosts.toml");
    let old = fs::read(&path).unwrap();
    assert_eq!(lists::newer_notice_at(&path), None);
    let file = lists::load_file(&path).unwrap();
    let names: Vec<&str> = file.lists.iter().map(|list| list.name.as_str()).collect();
    assert_eq!(names, ["edge-switches", "Lab racks"]);
    let saved = lists::save(&temp.0.join("copy.toml"), &file).unwrap();
    assert_eq!(saved, None);
    assert_eq!(fs::read(temp.0.join("copy.toml")).unwrap(), old);
    let known = &file.lists;
    // By pattern, by list member, by the group of a tab; a host of neither stays off.
    assert!(opted_in(
        &settings.checks,
        "sw-core-1.example.net",
        None,
        known
    ));
    assert!(opted_in(
        &settings.checks,
        "sw-edge-02.example.net",
        None,
        known
    ));
    assert!(opted_in(&settings.checks, "lab-rack-1", None, known));
    assert!(opted_in(
        &settings.checks,
        "anything",
        Some("Lab racks"),
        known
    ));
    assert!(!opted_in(&settings.checks, "web01", None, known));
}

/// Own check profiles: the new device is recognised, the replacement of a built-in one wins,
/// and nothing is warned about.
#[test]
fn the_own_check_profiles_of_2_5_load_without_a_warning() {
    let temp = TempDir::new();
    let (config_dir, _, _) = copied(&temp, VERSION);
    let before = files(&config_dir.join("check-profiles"));
    assert_eq!(before.len(), 2);
    let (profiles, warnings) =
        crate::modules::checks::profiles::Profiles::load(Some(&config_dir.join("check-profiles")));
    assert!(warnings.is_empty(), "{warnings:?}");
    let ids = profiles.ids();
    for id in ["examplenet-switch", "linux", "linux-debian", "junos"] {
        assert!(ids.iter().any(|known| known == id), "{id} in {ids:?}");
    }
    let keys = |id: &str| -> Vec<String> {
        profiles
            .checks(id)
            .into_iter()
            .map(|(key, _)| key)
            .collect()
    };
    assert_eq!(
        keys("examplenet-switch"),
        ["ports-down", "uptime", "version"]
    );
    assert_eq!(keys("linux"), ["failed-units", "filesystems"]);
    assert_eq!(files(&config_dir.join("check-profiles")), before);
}

/// 2.6 starts on a 2.5 config folder: no `triage/` folder is needed, the built-in sets load
/// and the 2.5 folders are left alone.
#[test]
fn the_triage_sets_of_2_6_need_nothing_of_a_2_5_folder() {
    let temp = TempDir::new();
    let (config_dir, _, _) = copied(&temp, VERSION);
    let folder = crate::modules::soc::triage::folder_beside(&config_dir.join("config.toml"));
    assert!(!folder.exists());
    let loaded = crate::modules::soc::triage::load(Some(&folder), &[]);
    assert!(loaded.refused.is_empty(), "{:?}", loaded.refused);
    assert!(loaded.sets.len() >= 3 && loaded.sets.iter().all(|set| set.builtin));
    assert!(!folder.exists());
}

/// `patina --check-config` finds nothing in the 2.5.x folders and changes no file.
#[test]
fn the_check_of_the_2_5_folders_finds_nothing_and_writes_nothing() {
    let temp = TempDir::new();
    let (config_dir, data, _) = copied(&temp, VERSION);
    let before = files(&temp.0);
    let notices = crate::config_check::notices(&config_dir.join("config.toml"), Some(&data));
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(files(&temp.0), before);
}

/// The files 2.5.0 took over from 2.4.x are the 2.4.x fixture's, byte for byte.
#[test]
fn the_files_of_2_4_in_the_2_5_folders_are_unchanged() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/upgrade");
    let (old, new) = (files(&root.join("2.4.x")), files(&root.join("2.5.x")));
    for (path, bytes) in &old {
        let name = path.strip_prefix(root.join("2.4.x")).unwrap();
        if name == std::path::Path::new("config/config.toml") {
            continue;
        }
        assert_eq!(
            new.get(&root.join("2.5.x").join(name)),
            Some(bytes),
            "{name:?}"
        );
    }
}
