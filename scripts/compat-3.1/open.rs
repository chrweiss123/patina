// SPDX-License-Identifier: GPL-3.0-or-later
//! Compatibility check, run inside a build of Patina 3.1.0 by `scripts/compat-3.1.sh` (it copies
//! this file to `src/modules/secrets/vault2/compat_open.rs` of a checkout of the tag `v3.1.0`):
//! opens the vault and the backups that a newer build wrote with "Unlock with the vault" on.
//! The files come from the folder named by `PATINA_COMPAT_DIR`: `vault2`, and every
//! `*.pvault` in it. Ignored, so a normal test run of 3.1.0 never looks for them.

use std::path::Path;

use super::super::vault::Password;
use super::locks::NoFactors;
use super::vault::{test_env, Credential, OpenOptions, Vault};

const PASSWORD: &[u8] = b"compat-test-password";

#[test]
#[ignore = "needs the files of a newer build (PATINA_COMPAT_DIR)"]
fn opens_the_files_of_a_newer_build() {
    let dir = std::env::var("PATINA_COMPAT_DIR").expect("PATINA_COMPAT_DIR");
    let dir = Path::new(&dir);
    let password = Password::new(PASSWORD);
    let credential = || Credential::Password {
        password: &password,
        factors: &NoFactors,
    };
    let vault = Vault::open(test_env(), &dir.join("vault2"), credential(), OpenOptions::default())
        .expect("the vault opens (no \"damaged\")");
    let count = vault.entries().count();
    assert!(count > 0, "the vault has its entries");
    let mut backups = 0;
    for file in std::fs::read_dir(dir).unwrap().flatten() {
        let path = file.path();
        if path.extension().is_some_and(|ext| ext == "pvault") {
            let found = Vault::check_backup(&test_env(), &path, credential())
                .unwrap_or_else(|err| panic!("{}: {err:?}", path.display()));
            assert_eq!(found, count, "{}", path.display());
            backups += 1;
        }
    }
    assert!(backups > 0, "at least one backup was checked");
    println!("3.1.0: vault with {count} entries and {backups} backup(s) open without \"damaged\"");
}
