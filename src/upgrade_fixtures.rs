// SPDX-License-Identifier: GPL-3.0-or-later
//! The upgrades from 1.0 and 2.1: testdata/upgrade/1.0.1/ and testdata/upgrade/2.1.0/ hold a
//! config folder and a data folder as Patina 1.0.1 and 2.1.0 wrote them (their writers produced
//! every file; see testdata/upgrade/README.md). This version reads all of it without a notice,
//! changes nothing on reading, keeps every value when it saves and needs no migration. The
//! plugins of 2.x are not read by 3.0 (plugin API 7 starts new).

use std::fs;
use std::path::{Path, PathBuf};

use super::tests::save_side_file;
use super::*;
use crate::test_dir::TempDir;

/// The folders of `version`, copied into a temporary home: (config folder
/// `<config home>/patina`, data folder).
fn copied(temp: &TempDir, version: &str) -> (PathBuf, PathBuf) {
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
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/upgrade")
        .join(version);
    let (config, data) = (temp.0.join("config/patina"), temp.0.join("data"));
    copy(&root.join("config"), &config);
    copy(&root.join("data"), &data);
    (config, data)
}

#[test]
fn the_settings_of_1_0_1_load_cleanly_and_keep_every_value() {
    settings_load_cleanly_and_keep_every_value("1.0.1");
}

/// The settings of `version`: no notice, no migration, every value written again, a stable save.
fn settings_load_cleanly_and_keep_every_value(version: &str) -> config::Settings {
    let temp = TempDir::new();
    let (config_dir, _) = copied(&temp, version);
    let path = config_dir.join("config.toml");
    let old = fs::read_to_string(&path).unwrap();
    // 3.0 reads no plain values of a 2.x config file (they live in settings.toml now); the
    // text reader still takes them in, as the import of an exported file does.
    let report = config::parse(&old);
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
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        crate::settings_app::file::without_plain(&written)
    );
    report.settings
}

#[test]
fn the_lists_of_1_0_1_load_cleanly_and_are_written_back_unchanged() {
    lists_load_cleanly_and_are_written_back_unchanged("1.0.1");
}

/// The lists 1.0 already had, in the folder of `version`: no notice, saved again byte for byte.
fn lists_load_cleanly_and_are_written_back_unchanged(version: &str) {
    let temp = TempDir::new();
    let (config_dir, _) = copied(&temp, version);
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
        if kind == Kind::Layouts {
            // The panes of 2.x are not read in 3.0 (see `formats_fixtures`).
            assert!(crate::layouts::parse(&old).lossy());
            continue;
        }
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
}

/// The notices of the check without the one about the layouts file: the panes of 2.x layouts
/// are not read in 3.0, so every old layouts file has exactly that one.
fn without_layouts(mut notices: Vec<String>) -> Vec<String> {
    let before = notices.len();
    notices.retain(|notice| !notice.contains("layouts file"));
    assert_eq!(before - notices.len(), 1, "{notices:#?}");
    notices
}

/// `patina --check-config` (what the package upgrade job of the CI runs on these files) finds
/// nothing and writes nothing.
#[test]
fn the_check_of_the_1_0_1_folders_finds_nothing_and_writes_nothing() {
    let temp = TempDir::new();
    let (config_dir, data) = copied(&temp, "1.0.1");
    let before = fs::read_dir(&config_dir).unwrap().count();
    let notices = crate::config_check::notices(&config_dir.join("config.toml"), Some(&data));
    assert!(without_layouts(notices).is_empty());
    assert_eq!(fs::read_dir(&config_dir).unwrap().count(), before);
}

/// Every file under `dir` with its bytes.
fn files(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut found = std::collections::BTreeMap::new();
    let mut todo = vec![dir.to_owned()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else {
                found.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
    }
    found
}

/// The settings of 2.1, with the keys 2.0 and 2.1 added (each changed from its default).
#[test]
fn the_settings_of_2_1_load_cleanly_and_keep_every_value() {
    let settings = settings_load_cleanly_and_keep_every_value("2.1.0");
    let defaults = config::Settings::default();
    assert_eq!(settings.terminal.clipboard_history_minutes, 45);
    assert!(!settings.terminal.time_hover && defaults.terminal.time_hover);
    let dialog = settings.general.settings_dialog;
    assert_eq!(
        (dialog.width, dialog.height, dialog.x, dialog.y),
        (1180, 760, 20, 85)
    );
    for zone in ["tz:America/New_York", "tz:Asia/Tokyo", "tz:UTC"] {
        assert!(
            settings.meter.items.iter().any(|item| item == zone),
            "{zone}"
        );
    }
}

/// The lists of 2.1 and the files 2.0 and 2.1 added: no notice, saved again byte for byte.
#[test]
fn the_lists_of_2_1_load_cleanly_and_are_written_back_unchanged() {
    lists_load_cleanly_and_are_written_back_unchanged("2.1.0");

    let temp = TempDir::new();
    let (config_dir, _) = copied(&temp, "2.1.0");
    let unchanged = |name: &str, old: &str| {
        let path = config_dir.join(name);
        assert_eq!(fs::read_to_string(&path).unwrap(), old, "{name}");
        assert!(!config::backup_path(&path).exists(), "{name}");
        assert!(!migration_backup_path(&path, 1, 1).exists(), "{name}");
    };

    let path = config_dir.join("workspaces.toml");
    let old = fs::read_to_string(&path).unwrap();
    assert_eq!(needs_migration(Kind::Workspaces, &old), None);
    let crate::workspaces::Reload::Loaded(loaded) = crate::workspaces::reload_from(&path) else {
        panic!("workspaces.toml");
    };
    assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
    assert_eq!(loaded.workspaces.list.len(), 2);
    let (saved, omitted) =
        crate::workspaces::save(&path, &loaded.workspaces, &mut config::Backups::default())
            .unwrap();
    assert_eq!((saved, omitted), (config::Saved::Written, 0));
    unchanged("workspaces.toml", &old);

    let path = config_dir.join(crate::host_info::FILE);
    let old = fs::read_to_string(&path).unwrap();
    assert_eq!(needs_migration(Kind::HostInfo, &old), None);
    let parsed = crate::host_info::load(&path).unwrap().unwrap();
    assert_eq!((parsed.dropped, parsed.newer), (0, None));
    assert_eq!(parsed.entries.len(), 3);
    assert_eq!(
        crate::host_info::save(&path, &parsed.entries).unwrap(),
        None
    );
    unchanged(crate::host_info::FILE, &old);

    let path = config_dir.join(crate::serial::FILE_NAME);
    let old = fs::read_to_string(&path).unwrap();
    let parsed = crate::serial::load(&path).unwrap();
    assert_eq!((parsed.dropped, parsed.newer), (0, false));
    assert_eq!(parsed.profiles.len(), 2);
    assert_eq!(crate::serial::save(&path, &parsed.profiles).unwrap(), None);
    unchanged(crate::serial::FILE_NAME, &old);

    let path = config_dir.join(crate::ai::levels::FILE_NAME);
    let old = fs::read_to_string(&path).unwrap();
    let (levels, notices) = crate::ai::levels::load(&path);
    assert!(notices.is_empty(), "{notices:?}");
    assert!(levels.on);
    crate::ai::levels::save(&path, &levels).unwrap();
    unchanged(crate::ai::levels::FILE_NAME, &old);

    // The connection types of 2.0 in hosts.toml.
    let hosts = crate::hosts::lists::load_file(&config_dir.join("hosts.toml")).unwrap();
    assert_eq!(hosts.connections.len(), 4);
}

/// The team library of 2.1 (what was synced, with a snippet and a plugin store entry): read
/// without a problem and written back unchanged.
#[test]
fn the_team_library_of_2_1_is_read_and_written_back_unchanged() {
    let temp = TempDir::new();
    let (_, data) = copied(&temp, "2.1.0");
    let dir = data.join(crate::library::store::DIR);
    let path = dir.join("ops-team").join(crate::library::store::FILE);
    let old = fs::read(&path).unwrap();
    let (libraries, unreadable) = crate::library::store::load_all(&dir);
    assert_eq!((libraries.len(), unreadable), (1, 0));
    let library = &libraries[0];
    assert_eq!(
        (library.id.as_str(), library.name.as_str()),
        ("ops-team", "Ops team")
    );
    assert!(library.fetch_at_start && library.commit.is_some());
    assert_eq!(library.items.len(), 3);
    assert_eq!(
        library.items["plugin-data/alarm-list/shared%2Ffilters.txt"].local,
        "shared/filters"
    );
    crate::library::store::save(&dir, library).unwrap();
    assert_eq!(fs::read(&path).unwrap(), old);
}

/// `patina --check-config` (what the package upgrade job of the CI runs) finds nothing in the
/// 2.1 folders and changes no file in them.
#[test]
fn the_check_of_the_2_1_folders_finds_nothing_and_writes_nothing() {
    let temp = TempDir::new();
    let (config_dir, data) = copied(&temp, "2.1.0");
    let before = files(&temp.0);
    let notices = crate::config_check::notices(&config_dir.join("config.toml"), Some(&data));
    assert!(without_layouts(notices).is_empty());
    assert_eq!(files(&temp.0), before);
}

/// The files the check reads since 2.2 (host info, serial consoles, AI levels, stored plugin
/// data, team libraries), broken: one notice each, and still no file changes (a broken store
/// is not set aside, as a start would do).
#[test]
fn the_check_reports_broken_2_1_files_without_changing_them() {
    let temp = TempDir::new();
    let (config_dir, data) = copied(&temp, "2.1.0");
    let append = |path: PathBuf, text: &str| {
        let old = fs::read_to_string(&path).unwrap();
        fs::write(path, old + text).unwrap();
    };
    append(
        config_dir.join("host-info.toml"),
        "\n[[info]]\nname = \"\"\n",
    );
    append(
        config_dir.join("serial.toml"),
        "\n[[serial]]\nname = \"x\"\n",
    );
    append(
        config_dir.join("ai-levels.toml"),
        "\n[[host]]\nlevel = \"secret\"\n",
    );
    let store = crate::plugin::store::dir(&data, "alarm-list").join(crate::plugin::store::FILE);
    fs::write(&store, "{\"version\":2,\"entries\":{}}").unwrap();
    fs::write(
        data.join("library/ops-team")
            .join(crate::library::store::FILE),
        "{}",
    )
    .unwrap();
    let before = files(&temp.0);
    let notices = crate::config_check::notices(&config_dir.join("config.toml"), Some(&data));
    let notices = without_layouts(notices);
    assert_eq!(notices.len(), 5, "{notices:#?}");
    for (notice, part) in notices.iter().zip([
        "host-info.toml",
        "serial.toml",
        "ai-levels.toml",
        "alarm-list",
        "library",
    ]) {
        assert!(notice.contains(part), "{notice}");
    }
    assert_eq!(files(&temp.0), before);
    fs::write(&store, "not json").unwrap();
    let notices = without_layouts(crate::config_check::notices(
        &config_dir.join("config.toml"),
        Some(&data),
    ));
    assert!(notices[3].contains("cannot be used"), "{notices:#?}");
    assert!(store.exists());
}
