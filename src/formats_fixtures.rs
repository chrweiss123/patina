// SPDX-License-Identifier: GPL-3.0-or-later
//! The files older Patina versions wrote (testdata/formats/<version>/, byte for byte as that
//! version's writer produced them) are read by this version without a notice, keep what they
//! hold, and migrate once with a backup. See testdata/formats/README.md.

use std::fs;
use std::path::{Path, PathBuf};

use super::tests::{mode, save_side_file};
use super::*;
use crate::test_dir::TempDir;

/// Every released version since 0.2.0, in order (0.3.0 and 0.5.0 have no tag), and 1.0.0: what
/// this version writes (see `the_files_this_version_writes_are_pinned`).
const VERSIONS: [&str; 18] = [
    "0.2.0", "0.2.1", "0.3.0", "0.4.0", "0.5.0", "0.5.1", "0.6.0", "0.6.1", "0.7.0", "0.7.1",
    "0.8.0", "0.8.1", "0.9.0", "0.10.0", "0.11.0", "0.12.0", "0.13.0", "1.0.0",
];

/// A file Patina writes (or, for the policy, reads), the kind in [`SPECS`] (`None`: a one-line
/// state file or a log without a format version), the first version that had it, and the
/// versions whose writer wrote it differently from the version before: the fixtures. A
/// version between two fixtures wrote the bytes of the older one. Patina 0.2.0 to 0.3.0
/// wrote no data files.
const COVERAGE: [(&str, Option<Kind>, &str, &[&str]); 28] = [
    (
        "config.toml",
        Some(Kind::Config),
        "0.4.0",
        &[
            "0.4.0", "0.5.0", "0.5.1", "0.6.0", "0.7.0", "0.8.0", "0.9.0", "0.13.0",
        ],
    ),
    (
        "session.json",
        Some(Kind::Session),
        "0.4.0",
        &["0.4.0", "0.5.0", "0.5.1", "0.6.0", "0.7.0", "0.8.0"],
    ),
    (
        "host-history.json",
        Some(Kind::HostHistory),
        "0.5.0",
        &["0.5.0"],
    ),
    (
        "hosts.toml",
        Some(Kind::Hosts),
        "0.5.0",
        &["0.5.0", "0.9.0", "1.0.0"],
    ),
    (
        "snippets.toml",
        Some(Kind::Snippets),
        "0.6.0",
        &["0.6.0", "0.8.0", "1.0.0"],
    ),
    ("last-seen-version", None, "0.6.0", &["0.6.0"]),
    ("crash-acknowledged", None, "0.6.0", &["0.6.0"]),
    (
        "output.log",
        Some(Kind::EvidenceLog),
        "0.6.0",
        &["0.6.0", "0.8.0"],
    ),
    // The documented example of 0.10.0; the keys of a colour scheme file are those of 0.6.0.
    ("theme-plum.toml", Some(Kind::Theme), "0.6.0", &["0.10.0"]),
    (
        "layouts.toml",
        Some(Kind::Layouts),
        "0.7.0",
        &["0.7.0", "0.8.0", "1.0.0"],
    ),
    (
        "plugin-grants.toml",
        Some(Kind::Grants),
        "0.8.0",
        &["0.8.0", "0.9.0", "0.12.0"],
    ),
    (
        "plugin-keys.toml",
        Some(Kind::PluginKeys),
        "0.8.0",
        &["0.8.0", "1.0.0"],
    ),
    (
        "broadcast-history.json",
        Some(Kind::BroadcastHistory),
        "0.9.0",
        &["0.9.0"],
    ),
    (
        "broadcast-selections.json",
        Some(Kind::BroadcastSelections),
        "0.9.0",
        &["0.9.0", "1.0.0"],
    ),
    (
        "rules.toml",
        Some(Kind::Rules),
        "0.11.0",
        &["0.11.0", "1.0.0"],
    ),
    ("rule-suggestions", None, "0.11.0", &["0.11.0"]),
    ("rules.log", None, "0.11.0", &["0.11.0"]),
    (
        "policy.toml",
        Some(Kind::Policy),
        "0.11.0",
        &["0.11.0", "0.12.0", "0.13.0"],
    ),
    (
        "tunnels.toml",
        Some(Kind::Tunnels),
        "0.12.0",
        &["0.12.0", "1.0.0"],
    ),
    (
        "plugin-origin.toml",
        Some(Kind::Origin),
        "0.12.0",
        &["0.12.0", "1.0.0"],
    ),
    (
        "plugin-repos.toml",
        Some(Kind::PluginRepos),
        "0.12.0",
        &["0.12.0", "1.0.0"],
    ),
    (
        "plugin-settings-demo.toml",
        Some(Kind::PluginSettings),
        "0.12.0",
        &["0.12.0", "1.0.0"],
    ),
    (
        "repo-state.toml",
        Some(Kind::RepoState),
        "0.12.0",
        &["0.12.0"],
    ),
    (
        "input-history.json",
        Some(Kind::InputHistory),
        "0.13.0",
        &["0.13.0"],
    ),
    (
        "evidence.log",
        Some(Kind::EvidenceLog),
        "0.13.0",
        &["0.13.0"],
    ),
    // The ids the stable files use (see `the_ids_of_the_stable_files_stay`).
    ("ids.txt", None, "1.0.0", &["1.0.0"]),
    ("running", Some(Kind::RunMarker), "1.0.0", &["1.0.0"]),
    // The crash recovery snapshot is a session file (format unchanged since 0.8.0).
    ("recovery.json", Some(Kind::Recovery), "1.0.0", &["1.0.0"]),
];

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/formats")
}

fn fixture(version: &str, name: &str) -> String {
    let path = dir().join(version).join(name);
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

fn index(version: &str) -> usize {
    VERSIONS
        .iter()
        .position(|known| *known == version)
        .unwrap_or_else(|| panic!("{version} is not in VERSIONS"))
}

#[test]
fn every_version_since_0_2_0_is_covered() {
    let mut listed = std::collections::BTreeSet::new();
    for (name, _, since, fixtures) in COVERAGE {
        assert!(!fixtures.is_empty(), "{name}");
        let mut last = index(since);
        for (n, version) in fixtures.iter().enumerate() {
            let at = index(version);
            assert!(
                at >= last && (n == 0 || at > last),
                "{name}: {version} out of order"
            );
            last = at;
            assert!(dir().join(version).join(name).is_file(), "{version}/{name}");
            listed.insert(format!("{version}/{name}"));
        }
    }
    // Every versioned kind but the export archive (see transfer/bundle.rs) has old files here,
    // and so will the workspaces, VPN profiles and relays once a released version has written them (new
    // in 2.0).
    for kind in Kind::ALL {
        if !matches!(
            kind,
            Kind::Export | Kind::Workspaces | Kind::Vpn | Kind::Relays | Kind::HostInfo
        ) {
            assert!(
                COVERAGE
                    .iter()
                    .any(|(_, covered, ..)| *covered == Some(kind)),
                "{kind:?} has no fixture"
            );
        }
    }
    // Nothing in testdata/formats that is not listed.
    for entry in fs::read_dir(dir()).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if name == "README.md" {
            continue;
        }
        index(&name);
        for file in fs::read_dir(entry.path()).unwrap() {
            let file = file.unwrap().file_name().into_string().unwrap();
            assert!(
                listed.contains(&format!("{name}/{file}")),
                "{name}/{file} is not in COVERAGE"
            );
        }
    }
    let readme = fs::read_to_string(dir().join("README.md")).unwrap();
    assert!(readme.contains("COVERAGE"), "testdata/formats/README.md");
}

/// The side files, each as every version wrote it.
const SIDE_FILES: [(Kind, &str, &str); 8] = [
    (Kind::Hosts, "0.5.0", "hosts.toml"),
    (Kind::Hosts, "0.9.0", "hosts.toml"),
    (Kind::Snippets, "0.6.0", "snippets.toml"),
    (Kind::Snippets, "0.8.0", "snippets.toml"),
    (Kind::Layouts, "0.7.0", "layouts.toml"),
    (Kind::Layouts, "0.8.0", "layouts.toml"),
    (Kind::Rules, "0.11.0", "rules.toml"),
    (Kind::Tunnels, "0.12.0", "tunnels.toml"),
];

#[test]
fn old_side_files_read_cleanly() {
    use crate::hosts::lists::{self, ListUser};
    let old = lists::parse_file(&fixture("0.5.0", "hosts.toml")).unwrap();
    assert_eq!(old.lists.len(), 3);
    assert_eq!(old.lists[0].name, "DNS live");
    assert_eq!(old.lists[0].user, ListUser::Other("root".into()));
    assert_eq!(old.lists[1].name, "Web \"prod\" ä");
    assert_eq!(old.lists[1].user, ListUser::Unset);
    assert!(old.lists[2].hosts.is_empty());
    assert!(old.notes.is_empty());
    let old = lists::parse_file(&fixture("0.9.0", "hosts.toml")).unwrap();
    assert!(old.lists[0].device_only);
    assert_eq!(old.lists[0].hosts[1].host, "dns-live-02");
    assert_eq!(old.lists[0].hosts[1].user.as_deref(), Some("admin"));
    assert_eq!(old.lists[1].user, ListUser::Own);
    assert_eq!(old.notes.len(), 2);
    assert_eq!(old.notes[0].host, "dns-live-01");

    for version in ["0.6.0", "0.8.0"] {
        let parsed = crate::snippets::parse(&fixture(version, "snippets.toml"));
        assert!(!parsed.lossy(), "{version}: {:?}", parsed.notices());
        assert!(parsed.notices().is_empty(), "{version}");
        let names: Vec<&str> = parsed
            .snippets
            .list
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, ["Disk usage", "Restart \"web\""], "{version}");
        assert!(
            parsed.snippets.list[0].text.contains("{{path}}"),
            "{version}"
        );
        assert!(parsed.snippets.list[1].text.contains('\n'), "{version}");
    }

    for (version, names) in [
        ("0.7.0", &["Ops", "Plain"][..]),
        ("0.8.0", &["Ops", "Plain", "Two windows"][..]),
    ] {
        // The panes of a tab are `[[layout.tab.pane]]` tables there: 3.0 does not read them
        // (a tab has one shell), says so and keeps the rest.
        let parsed = crate::layouts::parse(&fixture(version, "layouts.toml"));
        assert!(parsed.lossy(), "{version}");
        assert_eq!(parsed.dropped(), 0, "{version}");
        let found: Vec<&str> = parsed
            .layouts
            .list
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(found, names, "{version}");
        assert_eq!(parsed.layouts.list[0].active, 1, "{version}");
        assert_eq!(parsed.layouts.list[0].tabs.len(), 2, "{version}");
    }
    let parsed = crate::layouts::parse(&fixture("0.8.0", "layouts.toml"));
    assert_eq!(parsed.layouts.list[2].tabs.len(), 4);

    let parsed = crate::rules::file::parse(&fixture("0.11.0", "rules.toml"));
    assert!(!parsed.lossy(), "{:?}", parsed.notices());
    assert!(parsed.notices().is_empty(), "{:?}", parsed.notices());
    assert!(parsed.rules.automatic.enabled);
    assert_eq!(parsed.rules.automatic.allow, ["uptime"]);
    assert_eq!(parsed.rules.list.len(), 7);
    assert_eq!(parsed.rules.list[0].name, "Disk full");
    assert_eq!(parsed.rules.list[0].hosts, ["web-*"]);
    assert!(!parsed.rules.list[6].enabled);

    let parsed = crate::tunnels::file::parse(&fixture("0.12.0", "tunnels.toml"));
    assert!(!parsed.lossy());
    let names: Vec<&str> = parsed.set.list.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Database", "Proxy", "Share dev server"]);
    assert_eq!(parsed.set.list[0].ssh_port, Some(2222));
    assert_eq!(parsed.set.list[0].user.as_deref(), Some("deploy"));
    assert_eq!(parsed.set.list[0].jump.len(), 2);
}

#[test]
fn old_side_files_migrate_once_with_a_backup() {
    for (kind, version, name) in SIDE_FILES {
        let old = fixture(version, name);
        assert_eq!(toml_version(kind, &old), Some(0), "{version}/{name}");
        let temp = TempDir::new();
        let path = temp.0.join(spec(kind).file);
        fs::write(&path, &old).unwrap();
        let (notice, text) = save_side_file(kind, &path, &old);
        if kind == Kind::Layouts {
            // The panes of 2.x are not read, so the file cannot be kept as it is: the
            // plain backup of a file that loses content, with its notice.
            assert_eq!(
                fs::read_to_string(config::backup_path(&path)).unwrap(),
                old,
                "{version}/{name}"
            );
            assert!(notice.is_some(), "{version}/{name}");
            continue;
        }
        let backup = migration_backup_path(&path, 0, 1);
        assert_eq!(
            fs::read_to_string(&backup).unwrap(),
            old,
            "{version}/{name}"
        );
        assert_eq!(mode(&backup), 0o600, "{version}/{name}");
        assert_eq!(
            notice,
            Some(migrated_notice(kind, &backup)),
            "{version}/{name}"
        );
        // Nothing of the old file is lost: no second (lossy) backup.
        assert!(!config::backup_path(&path).exists(), "{version}/{name}");
        assert_eq!(toml_version(kind, &text), Some(1), "{version}/{name}");
        // The rewritten file holds what the old one held.
        let same = match kind {
            Kind::Hosts => {
                crate::hosts::lists::parse_file(&old).unwrap()
                    == crate::hosts::lists::parse_file(&text).unwrap()
            }
            Kind::Snippets => {
                crate::snippets::parse(&old).snippets == crate::snippets::parse(&text).snippets
            }
            Kind::Rules => {
                crate::rules::file::parse(&old).rules == crate::rules::file::parse(&text).rules
            }
            Kind::Tunnels => {
                crate::tunnels::file::parse(&old).set == crate::tunnels::file::parse(&text).set
            }
            // Layouts get fresh ids on every read: compare what they hold.
            _ => {
                let shape = |text: &str| -> Vec<(String, usize, usize)> {
                    crate::layouts::parse(text)
                        .layouts
                        .list
                        .iter()
                        .map(|layout| (layout.name.clone(), layout.active, layout.tabs.len()))
                        .collect()
                };
                shape(&old) == shape(&text)
            }
        };
        assert!(same, "{version}/{name}:\n{text}");
        // The next save neither backs up nor reports anything.
        let (notice, again) = save_side_file(kind, &path, &text);
        assert_eq!(notice, None, "{version}/{name}");
        assert_eq!(again, text, "{version}/{name}");
        assert!(
            !migration_backup_path(&path, 0, 2).exists(),
            "{version}/{name}"
        );
    }
}

#[test]
fn old_config_files_read_cleanly_and_save_without_a_backup() {
    let temp = TempDir::new();
    let path = temp.0.join("config.toml");
    for (_, _, _, versions) in COVERAGE.iter().filter(|entry| entry.0 == "config.toml") {
        for version in *versions {
            let old = fixture(version, "config.toml");
            let report = config::parse(&old);
            assert!(report.notices.is_empty(), "{version}: {:?}", report.notices);
            assert_eq!(needs_migration(Kind::Config, &old), None, "{version}");
            fs::write(&path, &old).unwrap();
            let saved = config::save(&path, &report.settings, &mut config::Backups::default());
            assert_eq!(saved.unwrap(), config::Saved::Written, "{version}");
            assert!(!config::backup_path(&path).exists(), "{version}");
            let again = config::load_from(&path);
            assert_eq!(again.settings, report.settings, "{version}");
        }
    }
    let settings = |version: &str| config::parse(&fixture(version, "config.toml")).settings;
    let old = settings("0.4.0");
    assert_eq!(old.general.language, config::LanguageSetting::German);
    assert_eq!(old.appearance.font_size, 15.0);
    assert_eq!(
        old.keys.get("new_tab").map(String::as_str),
        Some("ctrl+alt+t")
    );
    assert!(settings("0.5.0").hosts.keep_ended_connections);
    assert!(!settings("0.5.1").hosts.keep_ended_connections);
    let old = settings("0.6.0");
    assert_eq!(old.profiles.list.len(), 2);
    assert_eq!(old.profiles.default, "Work");
    // 0.8 wrote its default VPN interfaces: they become today's default.
    assert_eq!(
        settings("0.8.0").meter.vpn_interfaces,
        ["cscotun*", "tun*", "vpn*", "wg*"]
    );
    assert_eq!(
        settings("0.9.0").meter.vpn_interfaces,
        ["cscotun*", "wg*", "ppp0"]
    );
    let old = settings("0.13.0");
    assert_eq!(old.menu.hidden, ["block.copy_markdown", "block.run_again"]);
    assert_eq!(old.recording.redact_patterns, ["ACME-\\d{4}"]);
}

#[test]
fn old_policy_files_give_the_strictest_policy_and_colour_schemes_read_cleanly() {
    // 3.0 has no compatibility with the policy files of 2.x and before: such a file is the
    // strictest policy, never a looser one.
    for version in ["0.11.0", "0.12.0", "0.13.0"] {
        let parsed = crate::policy::parse(&fixture(version, "policy.toml"));
        assert_eq!(
            parsed.broken,
            Some(crate::policy::Unusable::OldFormat),
            "{version}"
        );
        assert_eq!(
            parsed.policy,
            crate::policy::Policy::strictest(),
            "{version}"
        );
    }
    let parsed = crate::themefile::parse("plum", &fixture("0.10.0", "theme-plum.toml"));
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    assert!(parsed.def.is_some());
}

#[test]
fn old_plugin_files_read_cleanly_and_are_backed_up_once() {
    use crate::plugin::{fixtures, install, manifest, repo, trust, Right};
    let manifest =
        manifest::parse(&fixtures::manifest("demo", &["palette", "status"], &[])).unwrap();
    for (version, rights, enabled, installed) in [
        (
            "0.8.0",
            &[Right::Palette, Right::Status][..],
            true,
            1_754_000_000,
        ),
        (
            "0.9.0",
            &[Right::Palette, Right::Status][..],
            true,
            1_760_000_000,
        ),
        ("0.12.0", &[Right::Status][..], false, 1_766_000_000),
    ] {
        let grants = install::parse_grants(&fixture(version, "plugin-grants.toml"), &manifest);
        assert_eq!(grants.rights, rights.iter().copied().collect(), "{version}");
        assert_eq!(grants.enabled, enabled, "{version}");
        assert_eq!(grants.installed, installed, "{version}");
        let again = install::serialize_grants(&grants);
        assert_eq!(
            install::parse_grants(&again, &manifest),
            grants,
            "{version}"
        );
    }
    let keys = trust::parse(&fixture("0.8.0", "plugin-keys.toml"));
    assert_eq!(keys.get("demo"), Some(fixtures::KEY_A));
    assert_eq!(keys.get("feed"), Some(fixtures::KEY_B));
    assert_eq!(trust::parse(&trust::serialize(&keys)), keys);
    assert_eq!(
        install::Origin::parse(&fixture("0.12.0", "plugin-origin.toml")),
        install::Origin::Repo {
            id: "team-tools".into()
        }
    );
    let repos = repo::parse_repo_file(&fixture("0.12.0", "plugin-repos.toml"));
    assert!(repos.check_daily);
    assert!(!repos.official_enabled);
    assert_eq!(repos.repos.len(), 2);
    assert_eq!(
        repo::parse_repo_file(&repo::serialize_repo_file(&repos)),
        repos
    );

    // Every plugin file but the repository cache gets its migration backup once.
    for (kind, version, name) in [
        (Kind::Grants, "0.8.0", "plugin-grants.toml"),
        (Kind::Grants, "0.12.0", "plugin-grants.toml"),
        (Kind::PluginKeys, "0.8.0", "plugin-keys.toml"),
        (Kind::Origin, "0.12.0", "plugin-origin.toml"),
        (Kind::PluginRepos, "0.12.0", "plugin-repos.toml"),
        (Kind::PluginSettings, "0.12.0", "plugin-settings-demo.toml"),
        (Kind::RepoState, "0.12.0", "repo-state.toml"),
    ] {
        let old = fixture(version, name);
        assert_eq!(toml_version(kind, &old), Some(0), "{version}/{name}");
        let temp = TempDir::new();
        let path = temp.0.join(name);
        fs::write(&path, &old).unwrap();
        backup_before_rewrite(&path, kind, 64 * 1024).unwrap();
        backup_before_rewrite(&path, kind, 64 * 1024).unwrap();
        let backup = migration_backup_path(&path, 0, 1);
        if kind == Kind::RepoState {
            assert!(!backup.exists(), "{version}/{name}");
        } else {
            assert_eq!(
                fs::read_to_string(&backup).unwrap(),
                old,
                "{version}/{name}"
            );
        }
        assert!(
            !migration_backup_path(&path, 0, 2).exists(),
            "{version}/{name}"
        );
    }
}

#[test]
fn old_state_files_read_cleanly() {
    // The sessions of 2.x keep their tabs as a tree of splits: 3.0 keeps pages and reads
    // none of them (the start is one fresh tab).
    for version in ["0.4.0", "0.5.0", "0.5.1", "0.6.0", "0.7.0", "0.8.0"] {
        assert!(
            crate::session_state::load(&dir().join(version).join("session.json")).is_none(),
            "{version}/session.json"
        );
    }

    let hosts = crate::hosts::history::load(&dir().join("0.5.0/host-history.json")).unwrap();
    assert_eq!(hosts.len(), 3);
    assert_eq!(hosts[0].host, "web01.example.org");
    assert_eq!(hosts[0].user.as_deref(), Some("deploy"));

    let (sent, dropped) =
        crate::modules::broadcast::history::parse(&fixture("0.9.0", "broadcast-history.json"))
            .unwrap();
    assert_eq!((sent.len(), dropped), (2, 0));
    assert_eq!(sent[0].command, "systemctl status nginx");
    assert_eq!(sent[1].hosts, ["web01", "db1", "#3"]);

    let (selections, dropped) =
        crate::modules::broadcast::saved::parse(&fixture("0.9.0", "broadcast-selections.json"))
            .unwrap();
    assert_eq!((selections.len(), dropped), (3, 0));
    assert_eq!(selections[0].name, "DNS live");
    assert_eq!(selections[2].patterns, ["db*", "*-db-*"]);

    let (hosts, dropped) =
        crate::editor::history::parse(&fixture("0.13.0", "input-history.json"), 1000).unwrap();
    assert_eq!((hosts.len(), dropped), (2, 0));
    assert_eq!(hosts[0].0, "web01.example.org");
    assert_eq!(hosts[0].1[1].command, "cd /srv\nls -la");

    assert_eq!(
        crate::whatsnew::read_last_seen(&dir().join("0.6.0")).as_deref(),
        Some("0.6.0")
    );
    let suggestions = crate::rules_suggest::Store::open(Some(&dir().join("0.11.0")));
    assert!(suggestions.handled("disk-watch", "disk-full"));
    assert!(suggestions.handled("disk-watch", "inode-low"));
    assert!(!suggestions.handled("disk-watch", "x"));

    // The crash marker of 0.6: the report it names is seen, a newer one is not.
    let temp = TempDir::new();
    fs::write(
        temp.0.join("crash-acknowledged"),
        fixture("0.6.0", "crash-acknowledged"),
    )
    .unwrap();
    fs::write(temp.0.join("crash-20261222-031500.txt"), "report").unwrap();
    assert_eq!(crate::crashlog::pending(&temp.0), None);
    fs::write(temp.0.join("crash-20261223-000000.txt"), "report").unwrap();
    assert_eq!(
        crate::crashlog::pending(&temp.0),
        Some(temp.0.join("crash-20261223-000000.txt"))
    );

    let lines = fixture("0.11.0", "rules.log");
    let fired: Vec<_> = lines.lines().map(crate::rulelog::parse_line).collect();
    assert_eq!(fired.len(), 5);
    assert!(fired.iter().all(Option::is_some), "{lines}");
    assert_eq!(fired[0].as_ref().unwrap().rule, "Disk full");
    assert_eq!(fired[3].as_ref().unwrap().pane, None);
}

#[test]
fn old_logs_read_cleanly() {
    use crate::modules::case::evidence::format::{self as log, LogKind};
    // 0.6 and 0.7 wrote the times in UTC.
    let old = log::parse(&fixture("0.6.0", "output.log"));
    assert_eq!(old.kind, LogKind::Legacy);
    assert_eq!(old.header.pane.as_deref(), Some("build"));
    assert_eq!(old.header.host.as_deref(), Some("web01.example.org"));
    assert_eq!(old.header.patina.as_deref(), Some("0.6.0"));
    assert_eq!(old.header.started, Some(1_797_909_300_000));
    assert_eq!(old.ended, Some(1_797_909_600_000));
    assert_eq!(old.records.len(), 5);
    let old = log::parse(&fixture("0.8.0", "output.log"));
    assert_eq!(old.kind, LogKind::Legacy);
    assert_eq!(old.header.pane, None);
    assert_eq!(old.header.started, Some(1_798_000_000_000));
    assert_eq!(old.ended, Some(1_798_000_200_000));
    assert_eq!(old.records.len(), 4);
    let evidence = log::parse(&fixture("0.13.0", "evidence.log"));
    assert_eq!(evidence.kind, LogKind::Evidence);
    assert_eq!(evidence.skipped, 0);
    assert_eq!(evidence.records.len(), 16);
    assert_eq!(evidence.header.user.as_deref(), Some("deploy"));
    assert_eq!(evidence.header.patina.as_deref(), Some("0.13.0"));
    assert_eq!(evidence.header.started, Some(1_798_192_798_000));
    assert_eq!(evidence.ended, Some(1_798_192_860_000));
}

/// The newest old file of each kind whose 1.0 format is pinned, and its name in
/// testdata/formats/1.0.0/ (what this version writes for it). `config.toml` is left out: new
/// settings are added to it in minor versions (configuration.md lists every key, see
/// `config::tests::configuration_md_documents_every_key`). Plugin settings are pinned from
/// fixed values (see `plugin_settings_written`): reading them needs the plugin's manifest.
const PINNED: [(Kind, &str, &str); 9] = [
    (Kind::Hosts, "0.9.0", "hosts.toml"),
    (Kind::Snippets, "0.8.0", "snippets.toml"),
    (Kind::Layouts, "0.8.0", "layouts.toml"),
    (Kind::Rules, "0.11.0", "rules.toml"),
    (Kind::Tunnels, "0.12.0", "tunnels.toml"),
    (
        Kind::BroadcastSelections,
        "0.9.0",
        "broadcast-selections.json",
    ),
    (Kind::PluginKeys, "0.8.0", "plugin-keys.toml"),
    (Kind::PluginRepos, "0.12.0", "plugin-repos.toml"),
    (Kind::Origin, "0.12.0", "plugin-origin.toml"),
];

/// What this version writes for the values of the 0.12.0 fixture `plugin-settings-demo.toml`
/// and a text that needs quoting: every kind of value a plugin setting has.
fn plugin_settings_written() -> String {
    use crate::plugin::settings::{self, Value};
    let values = settings::Values(
        [
            (
                "channels",
                Value::List(vec!["alerts".into(), "deploys".into()]),
            ),
            ("greeting", Value::Text("say \"hi\" \\ there".into())),
            ("interval", Value::Number(300)),
            ("notify", Value::Switch(true)),
            ("region", Value::Choice("eu-west".into())),
            ("server", Value::Text("https://status.example.org".into())),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect(),
    );
    settings::serialize_values("demo", &values)
}

/// What this version writes for `old` (a file of `kind`).
fn written(kind: Kind, old: &str) -> String {
    use crate::plugin::{install, repo, trust};
    match kind {
        Kind::BroadcastSelections => crate::modules::broadcast::saved::serialize(
            &crate::modules::broadcast::saved::parse(old).unwrap().0,
        ),
        Kind::PluginKeys => trust::serialize(&trust::parse(old)),
        Kind::PluginRepos => repo::serialize_repo_file(&repo::parse_repo_file(old)),
        Kind::Origin => install::Origin::parse(old).serialize(),
        _ => {
            let temp = TempDir::new();
            let path = temp.0.join(spec(kind).file);
            fs::write(&path, old).unwrap();
            save_side_file(kind, &path, old).1
        }
    }
}

/// A change of what Patina writes for a stable file shows up here: testdata/formats/1.0.0/ holds
/// the 1.0 format. `PATINA_BLESS=1 cargo test formats` rewrites the files after a deliberate
/// change (see docs/formats.md, "How a format changes"); the failure shows the new text.
#[test]
fn the_files_this_version_writes_are_pinned() {
    let bless = std::env::var_os("PATINA_BLESS").is_some_and(|value| value.to_str() == Some("1"));
    let mut changed = Vec::new();
    let mut pinned = Vec::new();
    for (kind, version, name) in PINNED {
        let text = written(kind, &fixture(version, name));
        // What 1.0 writes is read back to the same text.
        assert_eq!(written(kind, &text), text, "{name}");
        pinned.push((kind, name, text));
    }
    pinned.push((
        Kind::PluginSettings,
        "plugin-settings-demo.toml",
        plugin_settings_written(),
    ));
    for (kind, name, text) in pinned {
        assert_eq!(version_of(kind, &text), Some(1), "{name}");
        assert_eq!(needs_migration(kind, &text), None, "{name}");
        let path = dir().join("1.0.0").join(name);
        if fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            if bless {
                fs::write(&path, &text).unwrap();
            } else {
                changed.push(format!("----- testdata/formats/1.0.0/{name}\n{text}"));
            }
        }
    }
    assert!(
        changed.is_empty(),
        "what this version writes differs from testdata/formats/1.0.0/ (PATINA_BLESS=1 \
         rewrites it):\n{}",
        changed.join("\n")
    );
}

/// `<group> <id>` for every id a stable file holds: shortcut actions and context menu entries
/// (`[keys]`, `[menu] hidden`), colour schemes, the choices of the config file, meter items,
/// redaction categories, plugin rights, tunnel kinds, export areas, tab colours and the kinds of
/// rules.
fn ids() -> Vec<String> {
    fn add(ids: &mut Vec<String>, group: &str, list: Vec<String>) {
        ids.extend(list.into_iter().map(|id| format!("{group} {id}")));
    }
    fn names<T: Copy>(all: &[T], id: fn(T) -> &'static str) -> Vec<String> {
        all.iter().map(|value| id(*value).to_owned()).collect()
    }
    use crate::config::{
        CursorShapeSetting, GroupLayout, HistoryMode, LanguageSetting, LogLevelSetting, OnStart,
    };
    use crate::rules::{ActionKind, ConnEvent, MarkTarget, PaneKind, TriggerKind};
    let mut ids = Vec::new();
    let ids_ = &mut ids;
    add(
        ids_,
        "action",
        names(&crate::keymap::Action::ALL, crate::keymap::Action::id),
    );
    // The shortcuts of the features that moved into a module (`src/modules/`) are not typed
    // `Action`s any more; their ids are the commands the module brings.
    add(
        ids_,
        "action",
        crate::modules::BUILTINS
            .iter()
            .flat_map(|module| (module.contributes)().bindings)
            .map(|binding| binding.command.as_str().to_owned())
            .collect(),
    );
    add(
        ids_,
        "menu",
        crate::menu::ENTRIES
            .iter()
            .map(|entry| entry.id.to_owned())
            .collect(),
    );
    add(
        ids_,
        "scheme",
        crate::schemes::BUILT_IN
            .iter()
            .map(|scheme| scheme.id().to_owned())
            .collect(),
    );
    add(
        ids_,
        "language",
        names(LanguageSetting::ALL, LanguageSetting::id),
    );
    add(
        ids_,
        "log_level",
        names(LogLevelSetting::ALL, LogLevelSetting::id),
    );
    add(
        ids_,
        "cursor_shape",
        names(CursorShapeSetting::ALL, CursorShapeSetting::id),
    );
    add(
        ids_,
        "host_layout",
        names(GroupLayout::ALL, GroupLayout::id),
    );
    add(ids_, "on_start", names(OnStart::ALL, OnStart::id));
    add(
        ids_,
        "editor_history",
        names(&HistoryMode::ALL, HistoryMode::id),
    );
    add(
        ids_,
        "word_boundaries",
        names(
            &crate::extras::WordBoundaries::ALL,
            crate::extras::WordBoundaries::id,
        ),
    );
    add(
        ids_,
        "meter",
        crate::meter::Item::ALL
            .iter()
            .map(|item| item.id())
            .collect(),
    );
    add(
        ids_,
        "redact",
        names(
            &crate::modules::case::evidence::redact::Category::ALL,
            crate::modules::case::evidence::redact::Category::id,
        ),
    );
    add(
        ids_,
        "right",
        names(&crate::plugin::Right::ALL, crate::plugin::Right::id),
    );
    add(
        ids_,
        "tunnel",
        names(&crate::tunnels::Kind::ALL, crate::tunnels::Kind::id),
    );
    add(
        ids_,
        "area",
        names(&crate::transfer::Area::ALL, crate::transfer::Area::id),
    );
    add(
        ids_,
        "tab_color",
        names(
            &crate::session_state::TabColor::ALL,
            crate::session_state::TabColor::id,
        ),
    );
    add(
        ids_,
        "rule_trigger",
        names(TriggerKind::ALL, TriggerKind::id),
    );
    add(ids_, "rule_action", names(ActionKind::ALL, ActionKind::id));
    add(ids_, "rule_panes", names(PaneKind::ALL, PaneKind::id));
    add(
        ids_,
        "rule_connection",
        names(ConnEvent::ALL, ConnEvent::id),
    );
    add(ids_, "rule_mark", names(MarkTarget::ALL, MarkTarget::id));
    ids.sort_unstable();
    ids
}

/// The ids of testdata/formats/1.0.0/ids.txt stay: a file of 1.0 that uses one still means the
/// same to every 1.x version. New ids may come; `PATINA_BLESS=1 cargo test formats` adds them.
#[test]
fn the_ids_of_the_stable_files_stay() {
    let current = ids();
    let mut seen = std::collections::HashSet::new();
    for id in &current {
        assert!(seen.insert(id), "{id} twice");
    }
    let path = dir().join("1.0.0/ids.txt");
    if std::env::var_os("PATINA_BLESS").is_some_and(|value| value.to_str() == Some("1")) {
        fs::write(&path, current.join("\n") + "\n").unwrap();
    }
    let pinned = fs::read_to_string(&path).unwrap_or_default();
    assert!(
        pinned.lines().count() > 100,
        "testdata/formats/1.0.0/ids.txt should hold:\n{}",
        current.join("\n")
    );
    let gone: Vec<&str> = pinned
        .lines()
        .filter(|id| !current.iter().any(|known| known == id))
        .collect();
    assert!(
        gone.is_empty(),
        "ids of the 1.0 files that this version no longer knows (see docs/formats.md, \
         \"How a format changes\"): {gone:?}"
    );
}
