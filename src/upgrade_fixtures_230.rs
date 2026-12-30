// SPDX-License-Identifier: GPL-3.0-or-later
//! The upgrade from 2.3.0 to 2.3.1: testdata/upgrade/2.3.0/ holds a config folder, a data
//! folder and a state folder as Patina 2.3.0's own writers wrote them (see
//! testdata/upgrade/README.md): the settings with every key 2.2 and 2.3 added, the API 4
//! alarm-list with its grants, settings values and stored keys, and a session of two windows
//! with split panes, a host pane and a pinned tab. 3.0 reads the settings and the plugin data
//! unchanged, but not the session (it keeps pages, not trees); no `sidebar-widths.json` is
//! needed, and a session with plugin views is read leniently.

use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::session_state::testing::Layout;
use crate::session_state::{self, ViewSnap};
use crate::test_dir::TempDir;

/// The folders of `version` (a folder of testdata/upgrade/) copied into a temporary home:
/// (config folder `<config home>/patina`, data folder, state folder `<state home>/patina`).
pub(super) fn copied(temp: &TempDir, version: &str) -> (PathBuf, PathBuf, PathBuf) {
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
    let config = temp.0.join("config/patina");
    let data = temp.0.join("data");
    let state = temp.0.join("state/patina");
    copy(&root.join("config"), &config);
    copy(&root.join("data"), &data);
    copy(&root.join("state"), &state);
    (config, data, state)
}

/// Every file under `dir` with its bytes.
pub(super) fn files(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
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

#[test]
fn the_settings_of_2_3_load_cleanly_and_keep_every_value() {
    let temp = TempDir::new();
    let (config_dir, _, _) = copied(&temp, "2.3.0");
    let path = config_dir.join("config.toml");
    let old = fs::read_to_string(&path).unwrap();
    // 3.0 reads no plain values of a 2.x config file (see upgrade_fixtures.rs).
    let report = config::parse(&old);
    assert!(report.notices.is_empty(), "{:?}", report.notices);
    assert_eq!(needs_migration(Kind::Config, &old), None);
    // Every setting of the old file is written again with the same value.
    let written = config::serialize(&report.settings);
    let mut new = config::entries(&written);
    for (name, value) in config::entries(&old) {
        let at = new
            .iter()
            .position(|(known, kept)| *known == name && *kept == value)
            .unwrap_or_else(|| panic!("{name} = {value:?} is lost:\n{written}"));
        new.remove(at);
    }
    // The keys of 2.2 and 2.3, each changed from its default.
    let settings = &report.settings;
    assert_eq!(settings.meter.hidden_plugins, ["github"]);
    assert!(!settings.notifications.agents);
    assert_eq!(settings.notifications.agent_quiet_secs, 90);
    assert_eq!(
        settings.terminal.link_modifier,
        config::LinkModifier::CtrlShift
    );
    assert!(!settings.terminal.files_follow);
    // Saved without a backup; the next save changes nothing.
    let saved = config::save(&path, settings, &mut config::Backups::default());
    assert_eq!(saved.unwrap(), config::Saved::Written);
    assert!(!config::backup_path(&path).exists());
    let again = config::load_from(&path);
    assert!(again.notices.is_empty(), "{:?}", again.notices);
    assert_eq!(&again.settings, settings);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        crate::settings_app::file::without_plain(&written)
    );
}

/// alarm-list of 2.3.0 (API 4, installed from a file): grants, origin, settings values and
/// stored keys (`cache`, `filters`, `seen`) are read without a problem and written back
/// unchanged, and its module loads. Its sidebar gets the default widths (API 4 has no keys).
#[test]
fn the_alarm_list_of_2_3_is_listed_granted_and_loaded_as_before() {
    use crate::plugin::install::{self, Origin};
    use crate::plugin::{settings, store, Right};
    let temp = TempDir::new();
    let (config_dir, data, _) = copied(&temp, "2.3.0");
    let before = files(&data);
    let (installed, problems) = install::list(&data);
    assert!(problems.is_empty(), "{problems:?}");
    let [list] = &installed[..] else {
        panic!("{installed:?}")
    };
    assert_eq!((list.name(), list.manifest.api), ("alarm-list", 4));
    assert!(list.grants.enabled && list.key.is_none() && list.origin == Origin::File);
    assert_eq!(
        list.grants.rights.iter().copied().collect::<Vec<_>>(),
        [
            Right::Palette,
            Right::Status,
            Right::Network,
            Right::Panel,
            Right::MenuHost,
            Right::HoverHost,
            Right::StatusBar,
        ]
    );
    assert_eq!(
        list.grants.hosts,
        ["alarms.example.com".to_owned()].into_iter().collect()
    );
    let width = list.manifest.panel_width("alarms");
    assert_eq!(width, crate::plugin::manifest::PanelWidth::default());

    // Settings values: read without a problem, written back unchanged.
    let path = settings::values_path(config_dir.parent().unwrap(), "alarm-list");
    let old = fs::read_to_string(&path).unwrap();
    assert_eq!(needs_migration(Kind::PluginSettings, &old), None);
    let loaded = settings::load(&path, &list.manifest.settings);
    assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
    assert_eq!(
        settings::serialize_values("alarm-list", &loaded.values),
        old
    );

    // The stored keys, read as the running plugin reads them; nothing set aside or rewritten.
    let kv = store::open(&data, "alarm-list", store::MAX_TOTAL);
    assert_eq!(kv.keys(b"").unwrap(), ["cache", "filters", "seen"]);
    assert_eq!(kv.get(b"seen").unwrap().as_deref(), Some("[\"a-1\"]"));
    let filters: serde_json::Value =
        serde_json::from_str(&kv.get(b"filters").unwrap().unwrap()).unwrap();
    assert_eq!(filters["min_severity"], "major");
    drop(kv);
    assert_eq!(store::check(&data, "alarm-list"), None);
    assert_eq!(files(&data), before);

    // Grants and origin written back as they were; the module loads and answers.
    let path = list.dir.join("grants.toml");
    let old = fs::read_to_string(&path).unwrap();
    assert_eq!(needs_migration(Kind::Grants, &old), None);
    install::save_grants(list).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
    let origin = fs::read_to_string(list.dir.join("origin.toml")).unwrap();
    assert_eq!(list.origin.serialize(), origin);
    assert_eq!(files(&data), before);
    let keys = install::read_keys(&data).unwrap();
    let wasm = install::load_wasm(list, &keys).unwrap();
    let runtime = crate::plugin_rt::Runtime::start().unwrap();
    let timeout = std::time::Duration::from_secs(30);
    runtime
        .load_with("alarm-list", wasm, timeout, 4, None)
        .unwrap();
    let answer =
        crate::plugin::Caller::call(&runtime, "alarm-list", b"{}".to_vec(), timeout).unwrap();
    assert_eq!(answer, b"{}");
}

/// The panes of a layout, depth first: (working directory, host, profile, plugin view).
type Seen = (Option<String>, bool, Option<String>, Option<ViewSnap>);

fn panes(layout: &Layout, out: &mut Vec<Seen>) {
    match layout {
        Layout::Split { a, b, .. } => {
            panes(a, out);
            panes(b, out);
        }
        Layout::Pane {
            cwd,
            launch,
            profile,
            plugin_view,
            ..
        } => out.push((
            cwd.clone(),
            launch.is_some(),
            profile.clone(),
            plugin_view.clone(),
        )),
    }
}

fn panes_of(snapshot: &session_state::Snapshot) -> Vec<Vec<Seen>> {
    snapshot
        .tabs
        .iter()
        .map(|tab| {
            let mut out = Vec::new();
            panes(&session_state::testing::tree(tab), &mut out);
            out
        })
        .collect()
}

/// The session of 2.3.0 keeps its tabs as a tree of splits: 3.0 keeps layout pages and does
/// not read it (the start is one fresh tab; the file is left as it is). No
/// `sidebar-widths.json`: every plugin sidebar starts at its preferred width.
#[test]
fn the_session_of_2_3_is_not_read_and_stays_as_it_is() {
    let temp = TempDir::new();
    let (_, _, state) = copied(&temp, "2.3.0");
    let file = state.join("session.json");
    let old = fs::read(&file).unwrap();
    assert!(session_state::load(&file).is_none());
    assert_eq!(fs::read(&file).unwrap(), old);

    // The same panes as a page of this version are read: windows, tabs, panes.
    fs::write(
        &file,
        session_state::testing::upgrade(std::str::from_utf8(&old).unwrap()),
    )
    .unwrap();
    let snapshot = session_state::load(&file).expect("the session is read");
    assert_eq!(snapshot.window_counts(), [1, 1]);
    let shown = panes_of(&snapshot);
    assert_eq!(
        shown,
        [
            vec![
                (Some("/home/ops/projects".to_owned()), false, None, None),
                (Some("/home/ops".to_owned()), true, None, None),
                (
                    Some("/tmp".to_owned()),
                    false,
                    Some("Plain".to_owned()),
                    None
                ),
            ],
            vec![(Some("/var/log".to_owned()), false, None, None)],
        ]
    );
    assert_eq!(snapshot.tabs[1].options.name.as_deref(), Some("logs"));
    assert!(snapshot.tabs[1].options.pinned);

    // No widths file: nothing chosen, the preferred width of the manifest.
    let widths = crate::plugin_sidebar_width::Store::open(Some(state.join("sidebar-widths.json")));
    assert_eq!(widths.get("alarm-list", "alarms"), None);
    let size = crate::plugin::manifest::PanelWidth::default();
    assert_eq!(widths.width("alarm-list", "alarms", size, 1440.0), 340.0);
    assert!(!state.join("sidebar-widths.json").exists());
}

/// A session with plugin views, read by this version: views with names a manifest allows
/// come back, a view of the wrong shape or with bad names (or beside a connection) leaves a
/// plain pane, unknown keys are ignored.
#[test]
fn a_session_with_plugin_views_is_read_leniently() {
    let temp = TempDir::new();
    let (_, _, state) = copied(&temp, "2.3.0");
    let file = state.join("session.json");
    let old = fs::read_to_string(&file).unwrap();
    let mut value: serde_json::Value =
        serde_json::from_str(&session_state::testing::upgrade(&old)).unwrap();
    let view = serde_json::json!({"plugin": "alarm-list", "panel": "alarms"});
    // The first tab: a pane, then a split of the host pane and the pane with a profile.
    let root = &mut value["tabs"][0]["page"]["root"]["parts"];
    root[0]["node"]["state"]["plugin_view"] = view.clone();
    root[0]["node"]["state"]["later_key"] = serde_json::json!({"from": "a newer version"});
    let inner = &mut root[1]["node"]["parts"];
    inner[0]["node"]["state"]["plugin_view"] = view.clone();
    inner[1]["node"]["state"]["plugin_view"] = serde_json::json!("alarm-list");
    value["tabs"][1]["page"]["root"]["state"]["plugin_view"] =
        serde_json::json!({"plugin": "Alarm List", "panel": "alarms"});
    let mut third = value["tabs"][1].clone();
    third["page"]["id"] = 3.into();
    third["page"]["root"]["state"]["plugin_view"] = view.clone();
    value["tabs"].as_array_mut().unwrap().push(third);
    value["windows"][1]["tabs"] = serde_json::json!(2);
    fs::write(&file, serde_json::to_vec_pretty(&value).unwrap()).unwrap();

    let snapshot = session_state::load(&file).expect("the session is read");
    let view = Some(ViewSnap {
        plugin: "alarm-list".into(),
        panel: "alarms".into(),
    });
    let shown = panes_of(&snapshot);
    assert_eq!(shown.len(), 3);
    // The view beside a named pane's directory stays; beside a host it is dropped.
    assert_eq!(shown[0][0].3, view);
    assert!(shown[0][1].1 && shown[0][1].3.is_none());
    assert_eq!(shown[0][2].3, None, "a view of the wrong shape");
    assert_eq!(shown[1][0].3, None, "a view with a name no manifest allows");
    assert_eq!(shown[2][0].3, view);
    // Written and read again: the same.
    session_state::save(&file, &snapshot).unwrap();
    assert_eq!(session_state::load(&file), Some(snapshot));
}

/// `patina --check-config` finds nothing in the 2.3.0 folders and changes no file.
#[test]
fn the_check_of_the_2_3_folders_finds_nothing_and_writes_nothing() {
    let temp = TempDir::new();
    let (config_dir, data, _) = copied(&temp, "2.3.0");
    let before = files(&temp.0);
    let notices = crate::config_check::notices(&config_dir.join("config.toml"), Some(&data));
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(files(&temp.0), before);
}
