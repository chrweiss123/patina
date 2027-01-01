// SPDX-License-Identifier: GPL-3.0-or-later
//! The files an earlier 3.x release wrote (`testdata/upgrade/3.1.x`, written by a 3.1.0 build):
//! this version reads them without a notice, opens the vault and its backup with the password
//! and changes none of the files. The CI job "Upgrade from <old>" puts the same files in a home
//! folder between the two packages (ci/upgrade-check.sh); a package has no command that opens
//! a vault, so this test is where it is opened. `ci/upgrade_old.py` keeps the folder in step
//! with the job's old release.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::modules::secrets::vault::{Approval, Password};
use crate::modules::secrets::vault2::{
    Credential, Env, MemoryCounters, NoFactors, OpenOptions, Policy, Vault,
};
use crate::test_dir::TempDir;

const PASSWORD: &str = "fixture passphrase 3.1";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/upgrade/3.1.x")
}

/// Every file below `dir` by its relative name, with its bytes.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let name = path.strip_prefix(base).unwrap().display().to_string();
                out.insert(name, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn env() -> Env {
    Env::new(Policy::CURRENT, Arc::new(MemoryCounters::default()))
}

fn credential(password: &Password) -> Credential<'_> {
    Credential::Password {
        password,
        factors: &NoFactors,
    }
}

#[test]
fn the_settings_and_lists_of_3_1_are_read_without_a_notice_and_left_as_they_are() {
    let home = TempDir::new();
    let config = home.0.join("config/patina");
    fs::create_dir_all(&config).unwrap();
    for (name, bytes) in files(&fixture().join("config")) {
        fs::write(config.join(name), bytes).unwrap();
    }
    let before = files(&config);
    assert!(before.len() >= 8, "{:?}", before.keys());
    let notices = crate::config_check::notices(&config.join("config.toml"), None);
    assert!(notices.is_empty(), "{notices:?}");
    let settings = crate::config::load_from(&config.join("config.toml")).settings;
    assert_ne!(settings, crate::config::Settings::default());
    assert_eq!(settings.secrets.lock_after_minutes, 45);
    assert_eq!(files(&config), before, "reading changes no file");
    // The folders are 3.x's: the first start has nothing to rename.
    let bases = crate::first_start::Bases {
        home: home.0.clone(),
        config: home.0.join("config"),
        data: home.0.join("data"),
        state: home.0.join("state"),
        cache: home.0.join("cache"),
    };
    assert!(!crate::first_start::pending(&bases));
}

#[test]
fn the_vault_and_the_backup_of_3_1_open_with_the_password_and_stay_as_they_are() {
    let dir = TempDir::new();
    let secrets = fixture().join("data/secrets");
    for (name, bytes) in files(&secrets) {
        fs::write(dir.0.join(name), bytes).unwrap();
    }
    let before = files(&dir.0);
    let backups: Vec<_> = before
        .keys()
        .filter(|name| name.ends_with(".pvault"))
        .collect();
    assert_eq!(backups.len(), 1, "{:?}", before.keys());
    let password = Password::new(PASSWORD.as_bytes());
    let vault = Vault::open(
        env(),
        &dir.0.join("vault2"),
        credential(&password),
        OpenOptions::default(),
    )
    .expect("the vault of 3.1 opens");
    let mut found: Vec<_> = vault
        .entries()
        .map(|(name, entry)| {
            (
                name.as_str().to_owned(),
                entry.user().map(str::to_owned),
                entry.approval(),
                entry.value().as_str().map(str::to_owned),
            )
        })
        .collect();
    found.sort();
    let entry = |name: &str, user: Option<&str>, approval, value: &str| {
        (
            name.to_owned(),
            user.map(str::to_owned),
            approval,
            Some(value.to_owned()),
        )
    };
    assert_eq!(
        found,
        [
            entry(
                "backup-ssh",
                Some("backup"),
                Approval::ConfirmTouch,
                "passphrase for the backup key"
            ),
            entry(
                "deploy-token",
                None,
                Approval::Blocked,
                "ghp_invented_token_value"
            ),
            entry(
                "mail",
                Some("me@example.org"),
                Approval::Free,
                "mail-app-password"
            ),
            entry(
                "prod-db",
                Some("admin"),
                Approval::Confirm,
                "s3cret-db-2027"
            ),
        ]
    );
    let count = Vault::check_backup(&env(), &dir.0.join(backups[0]), credential(&password))
        .expect("the backup of 3.1 opens");
    assert_eq!(count, 4);
    drop(vault);
    assert_eq!(files(&dir.0), before, "opening changes no file");
    let wrong = Password::new(b"not the passphrase");
    assert!(Vault::open(
        env(),
        &dir.0.join("vault2"),
        credential(&wrong),
        OpenOptions::default()
    )
    .is_err());
}
