// SPDX-License-Identifier: GPL-3.0-or-later
//! The upgrade from 2.4.0 to this version: testdata/upgrade/2.4.x/ holds a config folder, a
//! data folder and a state folder as Patina 2.4.0's own writers wrote them (see
//! testdata/upgrade/README.md): the settings with a changed `[secrets]` section, a Secrets
//! vault with four entries (the default Argon2 cost of 2.4), the access log of script requests,
//! and the plugin, session and sidebar files of 2.3.x. This version reads all of it unchanged
//! and writes nothing back on reading.

use std::fs;

use super::upgrade_230::{copied, files};
use super::*;
use crate::modules::secrets::access::log::{AccessLog, Decision};
use crate::modules::secrets::vault::{Approval, NoFido, Password, Policy, SecretName, Vault};
use crate::test_dir::TempDir;

const VERSION: &str = "2.4.x";

#[test]
fn the_secrets_settings_of_2_4_load_cleanly_and_keep_every_value() {
    let temp = TempDir::new();
    let (config_dir, _, _) = copied(&temp, VERSION);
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
    // Every key of [secrets], changed from its default.
    let secrets = &report.settings.secrets;
    assert_eq!(secrets.lock_after_minutes, 45);
    assert_eq!(secrets.script_access, Approval::ConfirmTouch);
    assert_eq!(
        secrets.kdbx_files,
        [
            "/home/ops/work.kdbx",
            "/home/ops/home.kdbx\t/media/key/home.keyx"
        ]
    );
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

/// The vault of 2.4.0 (Argon2id 512 MiB, 3 passes, 4 lanes) unlocks with its passphrase, keeps
/// every entry as it was, is not encrypted again (its cost is today's) and is not rewritten.
#[test]
fn the_vault_of_2_4_unlocks_keeps_its_entries_and_is_not_rewritten() {
    let temp = TempDir::new();
    let (_, data, _) = copied(&temp, VERSION);
    let before = files(&data);
    let path = data.join("secrets/vault");
    let wrong = Password::new(b"fixture passphrase 2.5");
    assert!(Vault::unlock(&path, &wrong, &NoFido).is_err());
    let vault = Vault::unlock(&path, &Password::new(b"fixture passphrase 2.4"), &NoFido).unwrap();
    let cost = vault.kdf_params();
    assert_eq!(cost, Policy::CURRENT.target);
    assert!(Policy::CURRENT.acceptable(cost) && !Policy::CURRENT.weaker_than_target(cost));
    assert!(!vault.has_security_key());
    let names: Vec<&str> = vault.names().map(SecretName::as_str).collect();
    assert_eq!(
        names,
        ["alarm-token", "db-prod", "deploy-key-pass", "legacy-api"]
    );
    let get = |name: &str| vault.get(&SecretName::new(name).unwrap()).unwrap();
    let db = get("db-prod");
    assert_eq!(db.value().as_bytes(), b"Tr0ub4dor&3-invented");
    assert_eq!(db.user(), Some("admin"));
    assert_eq!(db.note(), "rotate yearly");
    assert_eq!(db.approval(), Approval::Confirm);
    assert_eq!(db.used_in(), ["db.example.com", "ssh://ops@db.example.com"]);
    assert!(db.created() > 0 && db.changed() >= db.created());
    let token = get("alarm-token");
    assert_eq!(token.value().as_bytes(), b"tok_0123456789abcdef-invented");
    assert_eq!((token.user(), token.note()), (None, ""));
    assert_eq!(token.approval(), Approval::Free);
    let deploy = get("deploy-key-pass");
    assert_eq!(deploy.note(), "line one\nline two with ä ö ü");
    assert_eq!(deploy.approval(), Approval::ConfirmTouch);
    assert_eq!(get("legacy-api").approval(), Approval::Blocked);
    drop(vault);
    assert_eq!(files(&data), before);
}

/// The access log of 2.4.0 is read line by line; opening it changes nothing.
#[test]
fn the_access_log_of_2_4_is_read_and_left_alone() {
    let temp = TempDir::new();
    let (_, _, state) = copied(&temp, VERSION);
    let before = files(&state);
    let log = AccessLog::open(Some(&state));
    let seen: Vec<_> = log
        .entries()
        .map(|r| (r.decision, r.level, r.names.as_str(), r.pid))
        .collect();
    assert_eq!(
        seen,
        [
            (Decision::Allowed, Some(Approval::Confirm), "db-prod", 4000),
            (
                Decision::DeniedUser,
                Some(Approval::Confirm),
                "db-prod,alarm-token",
                4001
            ),
            (
                Decision::DeniedBlocked,
                Some(Approval::Blocked),
                "legacy-api",
                4002
            ),
            (Decision::NotFound, None, "missing", 4003),
            (Decision::Locked, None, "alarm-token", 4004),
        ]
    );
    assert!(log.entries().all(|r| r.exe == "/usr/bin/patina"));
    drop(log);
    assert_eq!(files(&state), before);
}

/// The plugin, its settings values and stored keys, the session and the sidebar width of 2.3.x
/// are still what 2.4.0 wrote: read without a problem and written back byte for byte.
#[test]
fn the_plugin_session_and_widths_files_of_2_4_are_read_as_before() {
    use crate::plugin::{install, settings, store};
    let temp = TempDir::new();
    let (config_dir, data, state) = copied(&temp, VERSION);
    let (installed, problems) = install::list(&data);
    assert!(problems.is_empty(), "{problems:?}");
    let [list] = &installed[..] else {
        panic!("{installed:?}")
    };
    assert_eq!(list.name(), "alarm-list");
    let path = settings::values_path(config_dir.parent().unwrap(), "alarm-list");
    let old = fs::read_to_string(&path).unwrap();
    let loaded = settings::load(&path, &list.manifest.settings);
    assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
    assert_eq!(
        settings::serialize_values("alarm-list", &loaded.values),
        old
    );
    assert_eq!(store::check(&data, "alarm-list"), None);

    let file = state.join("session.json");
    let old = fs::read(&file).unwrap();
    // 3.0 keeps tabs as layout pages (session.json version 2): the 2.x file is not read, and
    // loading it changes nothing on disk.
    assert!(crate::session_state::load(&file).is_none());
    assert_eq!(fs::read(&file).unwrap(), old);

    let widths = crate::plugin_sidebar_width::Store::open(Some(state.join("sidebar-widths.json")));
    assert_eq!(widths.get("alarm-list", "alarms"), Some(380.0));
}

/// `patina --check-config` finds nothing in the 2.4.x folders and changes no file.
#[test]
fn the_check_of_the_2_4_folders_finds_nothing_and_writes_nothing() {
    let temp = TempDir::new();
    let (config_dir, data, _) = copied(&temp, VERSION);
    let before = files(&temp.0);
    let notices = crate::config_check::notices(&config_dir.join("config.toml"), Some(&data));
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(files(&temp.0), before);
}
