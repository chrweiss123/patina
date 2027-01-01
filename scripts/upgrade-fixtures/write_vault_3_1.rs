// SPDX-License-Identifier: GPL-3.0-or-later
//! Writes the files of `testdata/upgrade/3.1.x` that need Patina's own writers: the vault and its
//! backup (`data/secrets/`), the settings and the host inventory (`config/`). Run inside a build
//! of Patina 3.1.0 (see testdata/upgrade/README.md): copy this file to
//! `src/modules/secrets/vault2/upgrade_write.rs` of a checkout of the tag `v3.1.0`, add
//! `#[cfg(test)] mod upgrade_write;` to `vault2/mod.rs` and run
//! `PATINA_UPGRADE_IN=scripts/upgrade-fixtures/input PATINA_UPGRADE_OUT=<empty folder> cargo test --bin patina upgrade_write -- --ignored`.
//! The config file and the inventory are written from the hand-made files in `input/` by the
//! writers of 3.1.0 (`config::save_to`, which also writes `settings.toml`, and `inventory_store::serialize`), which also reject what
//! they do not know. The vault is what the app makes with the "Standard" protection preset (Argon2id 256 MiB,
//! 3 passes, 4 lanes) and the default cipher.

use std::path::Path;
use std::sync::Arc;

use super::super::vault::{Approval, NewEntry, Password, SecretName, SecretValue};
use super::aead::Cipher;
use super::kdf::{Policy, Preset};
use super::vault::{Env, Vault};
use super::{BackupLocks, MemoryCounters};

const PASSWORD: &str = "fixture passphrase 3.1";

fn entry(value: &str, user: Option<&str>, note: &str, approval: Approval) -> NewEntry {
    NewEntry {
        value: SecretValue::new(value.as_bytes()),
        user: user.map(str::to_owned),
        note: note.to_owned(),
        approval,
        used_in: Vec::new(),
    }
}

#[test]
#[ignore = "writes files: set PATINA_UPGRADE_OUT to an empty folder"]
fn upgrade_write() {
    let out = std::env::var("PATINA_UPGRADE_OUT").expect("PATINA_UPGRADE_OUT");
    let out = Path::new(&out);
    let env = Env::new(Policy::CURRENT, Arc::new(MemoryCounters::default()));
    let password = Password::new(PASSWORD.as_bytes());
    let (mut vault, _code) = Vault::create(
        env,
        &out.join("vault2"),
        &password,
        Cipher::XChaCha20Poly1305,
        Preset::Standard.params(4),
        None,
        "",
    )
    .expect("create");
    for (name, new) in [
        ("prod-db", entry("s3cret-db-2027", Some("admin"), "nightly rotation", Approval::Confirm)),
        ("mail", entry("mail-app-password", Some("me@example.org"), "", Approval::Free)),
        ("deploy-token", entry("ghp_invented_token_value", None, "CI only", Approval::Blocked)),
        ("backup-ssh", entry("passphrase for the backup key", Some("backup"), "", Approval::ConfirmTouch)),
    ] {
        vault.put(SecretName::new(name).unwrap(), new).expect("put");
    }
    vault.backup(out, &BackupLocks::All).expect("backup");
}

#[test]
#[ignore = "writes files: set PATINA_UPGRADE_IN and PATINA_UPGRADE_OUT"]
fn upgrade_write_config() {
    let input = std::env::var("PATINA_UPGRADE_IN").expect("PATINA_UPGRADE_IN");
    let out = std::env::var("PATINA_UPGRADE_OUT").expect("PATINA_UPGRADE_OUT");
    let (input, out) = (Path::new(&input), Path::new(&out));
    let report = crate::config::load_from(&input.join("config.toml"));
    assert!(report.notices.is_empty(), "{:?}", report.notices);
    // The plain values (they live in settings.toml) changed from their defaults.
    let mut settings = report.settings;
    settings.general.language = crate::config::LanguageSetting::German;
    settings.general.check_updates = false;
    settings.general.restore_session = false;
    settings.general.animations = false;
    settings.appearance.scheme = crate::config::SchemeSetting::PatinaLight;
    settings.appearance.font_size = 13.5;
    settings.appearance.ligatures = true;
    settings.appearance.ui_scale = 125;
    settings.terminal.cursor_shape = crate::config::CursorShapeSetting::Beam;
    settings.terminal.cursor_blink = true;
    settings.terminal.scrollback_lines = 20_000;
    settings.terminal.copy_on_select = true;
    settings.terminal.clipboard_history_minutes = 45;
    settings.notifications.enabled = false;
    settings.secrets.lock_after_minutes = 45;
    settings.secrets.script_access = Approval::ConfirmTouch;
    settings.extras.copy_markdown = true;
    crate::config::save_to(&out.join("config.toml"), &settings).expect("save");
    let text = std::fs::read_to_string(input.join("inventory.json")).unwrap();
    let (stored, dropped) = crate::inventory_store::parse(&text).expect("parse");
    assert_eq!(dropped, 0);
    let text = crate::inventory_store::serialize(&stored).expect("serialize");
    std::fs::write(out.join("inventory.json"), text).unwrap();
}
