// SPDX-License-Identifier: GPL-3.0-or-later
//! The dialogs through the whole application: the thread steps run in place (`inline`), with a
//! security key in memory and the smallest key derivation settings.

use std::sync::Arc;

use iced::keyboard::{key::Named, Key, Modifiers};

use super::*;
use crate::focus::Scope;
use crate::i18n::{set_language, Lang};
use crate::modules::secrets::session::testing::fake_key::FakeKey;
use crate::modules::secrets::settings::{Msg as PageMsg, Phase};
use crate::modules::secrets::vault::{Approval, NewEntry, SecretName, SecretValue};
use crate::modules::secrets::vault2::{Credential, NoFactors, OpenOptions, Vault};
use crate::settings_ui::{Category, Message as SettingsMessage};
use crate::{App, Message};

const PASSWORD: &str = "correct horse battery";

struct Rig {
    app: App,
    dir: crate::test_dir::TempDir,
}

impl Rig {
    fn new() -> Rig {
        let dir = crate::test_dir::TempDir::new();
        let mut app = crate::test_env::app();
        app.secrets =
            crate::modules::secrets::session::Secrets::new(Some(dir.path().join("vault")));
        app.secrets_ui.inline = Some(Arc::new(FakeKey::new(7)));
        app.open_settings();
        let _ = app.update(Message::Settings(SettingsMessage::Select(
            Category::Secrets,
        )));
        Rig { app, dir }
    }

    /// With a vault of 3.0 (`correct horse battery`, an entry) at the old place.
    fn with_legacy() -> (Rig, std::path::PathBuf) {
        let dir = crate::test_dir::TempDir::new();
        let old = dir.path().join("old-vault");
        let mut vault = crate::modules::secrets::vault::test_vault(&old);
        vault
            .put(
                SecretName::new("db").unwrap(),
                NewEntry {
                    value: SecretValue::new(b"Quince-47"),
                    user: Some("admin".into()),
                    note: String::new(),
                    approval: Approval::default(),
                    used_in: Vec::new(),
                },
            )
            .unwrap();
        drop(vault);
        let mut app = crate::test_env::app();
        app.secrets =
            crate::modules::secrets::session::Secrets::new(Some(dir.path().join("vault")))
                .with_legacy(Some(old.clone()));
        app.secrets_ui.inline = Some(Arc::new(FakeKey::new(7)));
        app.open_settings();
        let _ = app.update(Message::Settings(SettingsMessage::Select(
            Category::Secrets,
        )));
        (Rig { app, dir }, old)
    }

    /// Like [`Rig::with_legacy`], with the header of the old file damaged.
    fn with_damaged_legacy() -> (Rig, std::path::PathBuf) {
        let dir = crate::test_dir::TempDir::new();
        let old = dir.path().join("old-vault");
        drop(crate::modules::secrets::vault::test_vault(&old));
        let mut bytes = std::fs::read(&old).unwrap();
        bytes[..16].fill(0x55);
        std::fs::write(&old, bytes).unwrap();
        let mut app = crate::test_env::app();
        app.secrets =
            crate::modules::secrets::session::Secrets::new(Some(dir.path().join("vault")))
                .with_legacy(Some(old.clone()));
        app.secrets_ui.inline = Some(Arc::new(FakeKey::new(7)));
        app.open_settings();
        let _ = app.update(Message::Settings(SettingsMessage::Select(
            Category::Secrets,
        )));
        (Rig { app, dir }, old)
    }

    fn page(&self) -> &crate::modules::secrets::settings::State {
        &self.app.settings_dialog.as_ref().unwrap().secrets
    }

    fn dialogs(&self) -> &State {
        &self.page().dialogs
    }

    fn shown(&self) -> &Shown {
        &self.page().shown
    }

    fn msg(&mut self, msg: Msg) {
        let _ = self.app.update(Message::Settings(SettingsMessage::Secrets(
            PageMsg::Dialog(msg),
        )));
    }

    fn open(&mut self, kind: Open) {
        self.msg(Msg::Open(kind));
    }

    fn input(&mut self, field: Field, text: &str) {
        self.msg(Msg::Input(field, Typed::new(text.to_owned())));
    }

    fn tick(&mut self, tick: Tick) {
        self.msg(Msg::Tick(tick, true));
    }

    fn step(&self) -> Step {
        self.dialogs().form.step()
    }

    fn error(&self) -> Option<&str> {
        self.dialogs().form.error.as_deref()
    }

    /// A vault with `PASSWORD` through the dialog (High, XChaCha20-Poly1305, no code).
    fn make_vault(&mut self) {
        self.open(Open::Create);
        self.input(Field::Password, PASSWORD);
        self.input(Field::Repeat, PASSWORD);
        self.msg(Msg::Tick(Tick::Recovery, false));
        self.tick(Tick::Understood);
        self.msg(Msg::Submit);
        assert!(self.app.secrets.is_unlocked(), "{:?}", self.error());
        assert_eq!(self.step(), Step::Done);
        self.msg(Msg::Submit);
        assert!(!self.dialogs().is_open());
    }

    fn put(&mut self, name: &str, value: &str) {
        self.app
            .secrets
            .vault_mut()
            .unwrap()
            .put(
                SecretName::new(name).unwrap(),
                NewEntry {
                    value: SecretValue::new(value.as_bytes()),
                    user: None,
                    note: String::new(),
                    approval: Approval::default(),
                    used_in: Vec::new(),
                },
            )
            .unwrap();
    }

    fn names(&self) -> Vec<String> {
        self.app
            .secrets
            .vault()
            .map(|vault| {
                vault
                    .entries()
                    .map(|(name, _)| name.as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Opens the vault file with `password` (a check from outside).
    fn opens_with(&self, password: &str) -> bool {
        let path = self.app.secrets.path().unwrap();
        Vault::open(
            crate::modules::secrets::app::env(),
            path,
            Credential::Password {
                password: &Password::new(password.as_bytes()),
                factors: &NoFactors,
            },
            OpenOptions::default(),
        )
        .is_ok()
    }

    /// The text of the recovery code shown now.
    fn code(&self) -> String {
        self.shown()
            .job
            .recovery_code
            .as_ref()
            .expect("a recovery code")
            .as_str()
            .to_owned()
    }

    /// The two groups of the code the check asks for, typed and sent.
    fn verify_code(&mut self) {
        let code = self.code();
        let groups: Vec<&str> = code.split('-').collect();
        let [a, b] = self.dialogs().form.verify;
        self.input(Field::GroupA, groups[a]);
        self.input(Field::GroupB, groups[b]);
        self.msg(Msg::Submit);
    }
}

fn level_times(shown: &Shown) -> Vec<Option<Option<Duration>>> {
    [Level::Standard, Level::High, Level::Maximum]
        .iter()
        .map(|level| measured(shown, level.params().unwrap()))
        .collect()
}

// ----- create vault ---------------------------------------------------------------------------

#[test]
fn create_vault_measures_the_levels_makes_the_vault_and_shows_the_code_once() {
    let mut rig = Rig::new();
    assert_eq!(rig.shown().phase, Phase::NoVault);
    rig.open(Open::Create);
    assert!(rig.dialogs().is_open());
    assert_eq!(
        rig.dialogs().form.level(),
        Level::High,
        "High is the default"
    );
    // The unlock times of the three ready-made levels are there (measured, here a fixed fake).
    assert!(level_times(rig.shown()).iter().all(|time| time.is_some()));
    // Nothing typed: the dialog says what is missing.
    rig.msg(Msg::Submit);
    assert_eq!(
        rig.error(),
        Some(tr("The vault password needs at least 8 characters."))
    );
    rig.input(Field::Password, PASSWORD);
    rig.input(Field::Repeat, "something else");
    rig.msg(Msg::Submit);
    assert_eq!(rig.error(), Some(tr("The two passwords differ.")));
    rig.input(Field::Repeat, PASSWORD);
    rig.msg(Msg::Submit);
    assert!(
        rig.error()
            .is_some_and(|text| text.contains("stays closed")),
        "{:?}",
        rig.error()
    );
    assert!(
        !rig.app.secrets.exists(),
        "nothing is made before every point is met"
    );
    rig.tick(Tick::Understood);
    rig.msg(Msg::Submit);
    // The vault is there and open; the code is shown, and the typed passwords are gone.
    assert!(rig.app.secrets.is_unlocked());
    assert_eq!(rig.step(), Step::Code);
    let form = &rig.dialogs().form;
    assert!(form.password.is_empty() && form.repeat.is_empty());
    let kdf = rig.shown().info.kdf.unwrap();
    assert_eq!(Level::of(kdf), Level::High);
    assert_eq!(rig.shown().info.cipher, Some(Cipher::XChaCha20Poly1305));
    assert!(rig.shown().info.recovery);
    // "Next" waits for the tick; the code is checked by two groups typed back.
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Code);
    rig.tick(Tick::Stored);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Verify);
    rig.input(Field::GroupA, "XXXX");
    rig.input(Field::GroupB, "YYYY");
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Verify);
    assert!(rig.error().is_some());
    rig.verify_code();
    assert_eq!(rig.step(), Step::Done);
    // The code is wiped from the application once it was checked.
    assert!(rig.app.secrets_ui.recovery_code.is_none());
    assert!(rig.shown().job.recovery_code.is_none());
    rig.msg(Msg::Submit);
    assert!(!rig.dialogs().is_open());
}

#[test]
fn the_cards_the_cipher_and_the_second_factor_decide_what_is_made() {
    let mut rig = Rig::new();
    rig.open(Open::Create);
    rig.msg(Msg::Level(Level::Maximum));
    rig.msg(Msg::Cipher(Cipher::Cascade));
    rig.msg(Msg::Factor(FactorPick::SecurityKey));
    rig.input(Field::Password, PASSWORD);
    rig.input(Field::Repeat, PASSWORD);
    rig.msg(Msg::Tick(Tick::Recovery, false));
    rig.tick(Tick::Understood);
    rig.msg(Msg::Submit);
    assert!(rig.app.secrets.is_unlocked(), "{:?}", rig.error());
    assert_eq!(Level::of(rig.shown().info.kdf.unwrap()), Level::Maximum);
    assert_eq!(rig.shown().info.cipher, Some(Cipher::Cascade));
    assert!(rig.shown().has_key);
    assert!(!rig.shown().info.recovery);
    assert_eq!(rig.step(), Step::Done, "no code, so no code step");
}

#[test]
fn custom_values_are_held_to_the_floor_and_the_ceiling() {
    let mut rig = Rig::new();
    rig.open(Open::Create);
    rig.msg(Msg::Level(Level::Custom));
    rig.input(Field::Password, PASSWORD);
    rig.input(Field::Repeat, PASSWORD);
    rig.tick(Tick::Understood);
    // Below the floor of the test environment (64 KiB, so 0 MiB), and above the ceiling.
    rig.input(Field::Memory, "0");
    rig.msg(Msg::Submit);
    assert!(rig.error().is_some());
    rig.input(Field::Memory, "999");
    rig.msg(Msg::Submit);
    assert!(rig.error().is_some());
    rig.input(Field::Memory, "x");
    rig.msg(Msg::Submit);
    assert_eq!(
        rig.error(),
        Some(tr("Memory, passes and threads are whole numbers."))
    );
    assert!(!rig.app.secrets.exists());
    rig.input(Field::Memory, "2");
    rig.input(Field::Passes, "2");
    rig.input(Field::Threads, "1");
    rig.msg(Msg::Tick(Tick::Recovery, false));
    rig.msg(Msg::Submit);
    assert!(rig.app.secrets.is_unlocked(), "{:?}", rig.error());
    let kdf = rig.shown().info.kdf.unwrap();
    assert_eq!((kdf.mem_kib, kdf.passes), (2048, 2));
}

#[test]
fn a_weekly_backup_is_asked_for_with_its_folder_and_kept_in_the_settings() {
    let mut rig = Rig::new();
    rig.open(Open::Create);
    rig.input(Field::Password, PASSWORD);
    rig.input(Field::Repeat, PASSWORD);
    rig.msg(Msg::Tick(Tick::Recovery, false));
    rig.tick(Tick::Understood);
    rig.tick(Tick::Weekly);
    rig.msg(Msg::Submit);
    assert_eq!(
        rig.error(),
        Some(tr("Give the full path of the backup folder."))
    );
    let folder = rig.dir.path().join("backups");
    rig.input(Field::Dir, folder.to_str().unwrap());
    rig.msg(Msg::Submit);
    assert!(rig.app.secrets.is_unlocked());
    assert!(rig.app.settings.secrets.backup_weekly);
    assert_eq!(
        rig.app.settings.secrets.backup_dir,
        folder.to_str().unwrap()
    );
}

#[test]
fn cancel_wipes_the_form_and_a_code_on_screen() {
    let mut rig = Rig::new();
    rig.open(Open::Create);
    rig.input(Field::Password, PASSWORD);
    rig.msg(Msg::Cancel);
    assert!(!rig.dialogs().is_open());
    assert!(rig.dialogs().form.password.is_empty());
    // A code on screen goes with the dialog.
    rig.open(Open::Create);
    rig.input(Field::Password, PASSWORD);
    rig.input(Field::Repeat, PASSWORD);
    rig.tick(Tick::Understood);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Code);
    assert!(rig.app.secrets_ui.recovery_code.is_some());
    rig.msg(Msg::Cancel);
    assert!(rig.app.secrets_ui.recovery_code.is_none());
    assert!(rig.shown().job.recovery_code.is_none());
    assert!(rig.app.secrets.is_unlocked(), "the vault stays as it is");
}

// ----- change parameters, new key, password -------------------------------------------------

#[test]
fn change_parameters_seals_again_and_asks_before_lowering_the_protection() {
    let mut rig = Rig::new();
    rig.make_vault();
    rig.put("db", "Quince-47");
    rig.open(Open::Params);
    assert_eq!(
        rig.dialogs().form.level(),
        Level::High,
        "starts at the vault's level"
    );
    rig.msg(Msg::Level(Level::Maximum));
    rig.msg(Msg::Submit);
    assert_eq!(rig.error(), Some(tr("Type the vault password.")));
    rig.input(Field::Current, "wrong password");
    rig.msg(Msg::Submit);
    assert!(rig.error().is_some(), "a wrong password is told");
    assert_eq!(Level::of(rig.shown().info.kdf.unwrap()), Level::High);
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Done, "{:?}", rig.error());
    assert_eq!(Level::of(rig.shown().info.kdf.unwrap()), Level::Maximum);
    assert_eq!(rig.names(), ["db"]);
    rig.msg(Msg::Submit);
    // Lowering needs the tick.
    rig.open(Open::Params);
    rig.msg(Msg::Level(Level::Standard));
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::Submit);
    assert_eq!(
        rig.error(),
        Some(tr("Tick that you lower the protection on purpose."))
    );
    rig.tick(Tick::Weaker);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Done, "{:?}", rig.error());
    assert_eq!(Level::of(rig.shown().info.kdf.unwrap()), Level::Standard);
    assert!(rig.opens_with(PASSWORD));
}

#[test]
fn the_progress_of_a_long_job_reaches_the_dialog_and_moves_with_the_tick() {
    use crate::modules::secrets::vault2::{Phase as Step2, Progress};
    let mut rig = Rig::new();
    rig.make_vault();
    rig.open(Open::NewKey);
    rig.input(Field::Current, PASSWORD);
    // As a thread would report it.
    rig.app.secrets_ui.working = Some(crate::modules::secrets::app::Working::Job);
    rig.app.secrets_ui.progress.set(Progress {
        phase: Step2::Encrypt,
        done: 3,
        total: 12,
    });
    let _ = rig.app.secrets_dialogs_tick();
    let progress = rig.shown().job.progress.expect("progress");
    assert_eq!((progress.done, progress.total), (3, 12));
    // While it works the dialog takes no input and builds a bar.
    rig.msg(Msg::Cipher(Cipher::Cascade));
    assert_ne!(rig.dialogs().form.cipher(), Cipher::Cascade);
    crate::present_view::start_recording();
    let _ = rig.dialogs().view(rig.shown(), 900.0);
    let seen = crate::present_view::take_shown().join("\n");
    assert!(seen.contains("3 / 12"), "{seen}");
    rig.app.secrets_ui.progress.set(Progress {
        phase: Step2::Encrypt,
        done: 9,
        total: 12,
    });
    let _ = rig.app.secrets_dialogs_tick();
    assert_eq!(rig.shown().job.progress.unwrap().done, 9);
}

#[test]
fn a_new_key_and_cipher_seal_every_entry_again() {
    let mut rig = Rig::new();
    rig.make_vault();
    rig.put("db", "Quince-47");
    rig.put("api", "Tamarind-99");
    rig.open(Open::NewKey);
    assert_eq!(rig.dialogs().form.cipher(), Cipher::XChaCha20Poly1305);
    rig.msg(Msg::Cipher(Cipher::Aes256GcmSiv));
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Done, "{:?}", rig.error());
    assert_eq!(rig.shown().info.cipher, Some(Cipher::Aes256GcmSiv));
    assert_eq!(rig.names(), ["api", "db"]);
    assert!(rig.opens_with(PASSWORD));
}

#[test]
fn a_new_key_of_a_vault_with_a_recovery_code_brings_a_new_code() {
    let mut rig = Rig::new();
    rig.open(Open::Create);
    rig.input(Field::Password, PASSWORD);
    rig.input(Field::Repeat, PASSWORD);
    rig.tick(Tick::Understood);
    rig.msg(Msg::Submit);
    let first = rig.code();
    rig.msg(Msg::Cancel);
    rig.open(Open::NewKey);
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Code, "{:?}", rig.error());
    assert_ne!(rig.code(), first, "the old code is void");
}

#[test]
fn the_password_changes_after_the_checks_and_the_old_one_stops_working() {
    let mut rig = Rig::new();
    rig.make_vault();
    rig.open(Open::Password);
    rig.msg(Msg::Submit);
    assert_eq!(rig.error(), Some(tr("Type the current password.")));
    rig.input(Field::Current, PASSWORD);
    rig.input(Field::Password, "short");
    rig.msg(Msg::Submit);
    assert_eq!(
        rig.error(),
        Some(tr("The vault password needs at least 8 characters."))
    );
    rig.input(Field::Password, "new horse battery");
    rig.input(Field::Repeat, "new horse batter");
    rig.msg(Msg::Submit);
    assert_eq!(rig.error(), Some(tr("The two passwords differ.")));
    rig.input(Field::Repeat, "new horse battery");
    rig.input(Field::Current, "not the password");
    rig.msg(Msg::Submit);
    assert!(rig.error().is_some(), "a wrong current password is refused");
    assert!(rig.opens_with(PASSWORD));
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Done, "{:?}", rig.error());
    assert!(rig.dialogs().form.password.is_empty() && rig.dialogs().form.current.is_empty());
    assert!(!rig.opens_with(PASSWORD));
    assert!(rig.opens_with("new horse battery"));
}

// ----- factors, recovery code ---------------------------------------------------------------

#[test]
fn a_security_key_and_a_spare_are_added_and_removed_with_a_second_press() {
    let mut rig = Rig::new();
    rig.make_vault();
    rig.open(Open::Factors);
    // Every change of the locks asks for the vault password first.
    rig.msg(Msg::AddKey);
    assert_eq!(rig.error(), Some(tr("Type the vault password.")));
    assert!(rig.shown().info.factors.is_empty());
    rig.input(Field::Current, "not the password");
    rig.msg(Msg::AddKey);
    assert!(
        rig.shown().info.factors.is_empty(),
        "a wrong password adds nothing"
    );
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::AddKey);
    assert_eq!(rig.shown().info.factors.len(), 1, "{:?}", rig.error());
    // With one key only, the dialog warns (the text is in the body).
    crate::present_view::start_recording();
    let _ = rig.dialogs().view(rig.shown(), 900.0);
    let seen = crate::present_view::take_shown().join("\n");
    assert!(seen.contains("Only one security key"), "{seen}");
    // A spare key.
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::AddKey);
    assert_eq!(rig.shown().info.factors.len(), 2);
    crate::present_view::start_recording();
    let _ = rig.dialogs().view(rig.shown(), 900.0);
    let seen = crate::present_view::take_shown().join("\n");
    assert!(!seen.contains("Only one security key"), "{seen}");
    // Remove: the first press only marks it.
    let id = rig.shown().info.factors[0].id;
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::RemoveLock(id));
    assert_eq!(rig.shown().info.factors.len(), 2);
    assert_eq!(rig.dialogs().form.remove, Some(id));
    rig.msg(Msg::RemoveLock(id));
    assert_eq!(rig.shown().info.factors.len(), 1);
    // Remove every factor: needs the tick first.
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::RemoveFactors);
    assert!(rig.error().is_some());
    assert_eq!(rig.shown().info.factors.len(), 1);
    rig.tick(Tick::Confirm);
    rig.msg(Msg::RemoveFactors);
    assert!(rig.shown().info.factors.is_empty());
    assert!(!rig.shown().has_key);
}

#[test]
fn a_key_file_is_added_by_its_full_path() {
    let mut rig = Rig::new();
    rig.make_vault();
    let file = rig.dir.path().join("vault.key");
    std::fs::write(&file, b"some bytes that make a key file").unwrap();
    rig.open(Open::Factors);
    rig.input(Field::Current, PASSWORD);
    rig.input(Field::KeyFile, "relative.key");
    rig.msg(Msg::AddKeyFile);
    assert_eq!(rig.error(), Some(tr("Give the full path of the key file.")));
    assert!(rig.shown().info.factors.is_empty());
    rig.input(Field::KeyFile, file.to_str().unwrap());
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::AddKeyFile);
    assert_eq!(rig.shown().info.factors.len(), 1, "{:?}", rig.error());
    assert_eq!(
        rig.shown().info.factors[0].kind,
        crate::modules::secrets::vault2::FactorKind::KeyFile
    );
}

#[test]
fn a_new_recovery_code_needs_the_tick_and_is_shown_once_like_the_first() {
    let mut rig = Rig::new();
    rig.open(Open::Create);
    rig.input(Field::Password, PASSWORD);
    rig.input(Field::Repeat, PASSWORD);
    rig.tick(Tick::Understood);
    rig.msg(Msg::Submit);
    let first = rig.code();
    rig.tick(Tick::Stored);
    rig.msg(Msg::Submit);
    rig.verify_code();
    rig.msg(Msg::Submit);
    rig.open(Open::Recovery);
    rig.msg(Msg::Submit);
    assert_eq!(rig.error(), Some(tr("Type the vault password.")));
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::Submit);
    assert_eq!(
        rig.error(),
        Some(tr("Tick that the old code stops working."))
    );
    rig.tick(Tick::Confirm);
    rig.input(Field::Current, "not the password");
    rig.msg(Msg::Submit);
    assert!(rig.error().is_some(), "a wrong password makes no code");
    assert!(rig.shown().job.recovery_code.is_none());
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Code, "{:?}", rig.error());
    assert_ne!(rig.code(), first);
    // Giving up wipes it.
    rig.msg(Msg::Cancel);
    assert!(rig.app.secrets_ui.recovery_code.is_none());
}

#[test]
fn the_first_key_file_brings_a_new_code_and_a_later_new_key_asks_for_the_file() {
    let mut rig = Rig::new();
    rig.open(Open::Create);
    rig.input(Field::Password, PASSWORD);
    rig.input(Field::Repeat, PASSWORD);
    rig.tick(Tick::Understood);
    rig.msg(Msg::Submit);
    let first = rig.code();
    rig.tick(Tick::Stored);
    rig.msg(Msg::Submit);
    rig.verify_code();
    rig.msg(Msg::Submit);
    let file = rig.dir.path().join("vault.key");
    std::fs::write(&file, b"some bytes that make a key file").unwrap();
    rig.open(Open::Factors);
    rig.input(Field::Current, PASSWORD);
    rig.input(Field::KeyFile, file.to_str().unwrap());
    rig.msg(Msg::AddKeyFile);
    // The first factor gives the vault a new key, and with it a new recovery code.
    assert_eq!(rig.step(), Step::Code, "{:?}", rig.error());
    let second = rig.code();
    assert_ne!(second, first);
    rig.msg(Msg::Cancel);
    rig.open(Open::Recovery);
    crate::present_view::start_recording();
    let _ = rig.dialogs().view(rig.shown(), 900.0);
    let seen = crate::present_view::take_shown().join("\n");
    assert!(seen.contains(tr("Key file of the vault")), "{seen}");
    rig.tick(Tick::Confirm);
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::Submit);
    assert!(rig.error().is_some(), "without the key file no new key");
    assert!(rig.shown().job.recovery_code.is_none());
    rig.input(Field::OwnKeyFile, file.to_str().unwrap());
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Code, "{:?}", rig.error());
    assert_ne!(rig.code(), second);
}

// ----- backup and restore ---------------------------------------------------------------------

fn backups_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "pvault"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

#[test]
fn a_backup_is_written_to_the_folder_and_the_folder_is_remembered() {
    let mut rig = Rig::new();
    rig.make_vault();
    rig.put("db", "Quince-47");
    let folder = rig.dir.path().join("saves");
    rig.open(Open::Backup);
    rig.input(Field::Dir, "saves");
    rig.msg(Msg::Submit);
    assert_eq!(
        rig.error(),
        Some(tr("Give the full path of the backup folder."))
    );
    rig.input(Field::Dir, folder.to_str().unwrap());
    rig.tick(Tick::Weekly);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Done, "{:?}", rig.error());
    assert_eq!(backups_in(&folder).len(), 1);
    assert!(rig.app.settings.secrets.backup_weekly);
    assert_eq!(
        rig.app.settings.secrets.backup_dir,
        folder.to_str().unwrap()
    );
    // The next time the dialog starts from what was kept.
    rig.msg(Msg::Submit);
    rig.open(Open::Backup);
    assert_eq!(rig.dialogs().form.dir.as_str(), folder.to_str().unwrap());
    assert!(rig.dialogs().form.weekly);
}

#[test]
fn a_restore_checks_the_backup_and_puts_the_vault_back() {
    let mut rig = Rig::new();
    rig.make_vault();
    rig.put("db", "Quince-47");
    let folder = rig.dir.path().join("saves");
    rig.open(Open::Backup);
    rig.input(Field::Dir, folder.to_str().unwrap());
    rig.msg(Msg::Submit);
    let backup = backups_in(&folder).remove(0);
    rig.msg(Msg::Submit);
    // The vault changes after the backup.
    rig.put("api", "Tamarind-99");
    assert_eq!(rig.names(), ["api", "db"]);
    // To the restore dialog from the backup dialog.
    rig.open(Open::Backup);
    rig.msg(Msg::ToRestore);
    assert_eq!(rig.dialogs().form.kind, Some(Open::Restore));
    rig.msg(Msg::Submit);
    assert_eq!(
        rig.error(),
        Some(tr("Give the full path of the backup file."))
    );
    rig.input(Field::File, backup.to_str().unwrap());
    rig.msg(Msg::Submit);
    assert_eq!(
        rig.error(),
        Some(tr("Type the vault password of the backup."))
    );
    rig.input(Field::Password, PASSWORD);
    rig.msg(Msg::Submit);
    assert_eq!(
        rig.error(),
        Some(tr("Tick that the backup replaces the vault."))
    );
    rig.tick(Tick::Confirm);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Done, "{:?}", rig.error());
    assert!(rig.app.secrets.is_unlocked());
    assert_eq!(rig.names(), ["db"], "the vault is the one of the backup");
    assert!(rig.dialogs().form.password.is_empty());
}

#[test]
fn a_restore_says_why_a_backup_is_refused() {
    use crate::modules::secrets::vault2::Error;
    let mut rig = Rig::new();
    rig.make_vault();
    let folder = rig.dir.path().join("saves");
    rig.open(Open::Backup);
    rig.input(Field::Dir, folder.to_str().unwrap());
    rig.msg(Msg::Submit);
    let backup = backups_in(&folder).remove(0);
    rig.msg(Msg::Submit);
    // A file that is no backup.
    let garbage = rig.dir.path().join("garbage.pvault");
    std::fs::write(&garbage, b"not a vault at all, just some bytes of text").unwrap();
    rig.open(Open::Restore);
    rig.input(Field::File, garbage.to_str().unwrap());
    rig.input(Field::Password, PASSWORD);
    rig.tick(Tick::Confirm);
    rig.msg(Msg::Submit);
    assert_eq!(rig.error(), Some(Error::BackupInvalid.to_string().as_str()));
    // A wrong password.
    rig.input(Field::File, backup.to_str().unwrap());
    rig.input(Field::Password, "wrong horse battery");
    rig.msg(Msg::Submit);
    assert_eq!(rig.error(), Some(Error::Unlock.to_string().as_str()));
    // A recovery code that is no code.
    rig.tick(Tick::UseCode);
    rig.input(Field::Code, "not a code");
    rig.msg(Msg::Submit);
    assert_eq!(rig.error(), Some(Error::RecoveryCode.to_string().as_str()));
    // The vault of the computer was never touched by any of it.
    assert!(rig.opens_with(PASSWORD));
}

#[test]
fn a_backup_with_weaker_settings_than_the_vault_had_needs_the_tick() {
    use crate::modules::secrets::vault2::Error;
    let mut rig = Rig::new();
    rig.make_vault();
    let folder = rig.dir.path().join("saves");
    rig.open(Open::Backup);
    rig.input(Field::Dir, folder.to_str().unwrap());
    rig.msg(Msg::Submit);
    let backup = backups_in(&folder).remove(0);
    rig.msg(Msg::Submit);
    // The vault gets stronger settings; the backup is from before.
    rig.open(Open::Params);
    rig.msg(Msg::Level(Level::Maximum));
    rig.input(Field::Current, PASSWORD);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Done, "{:?}", rig.error());
    rig.msg(Msg::Submit);
    rig.open(Open::Restore);
    rig.input(Field::File, backup.to_str().unwrap());
    rig.input(Field::Password, PASSWORD);
    rig.tick(Tick::Confirm);
    rig.msg(Msg::Submit);
    assert_eq!(rig.error(), Some(Error::Downgrade.to_string().as_str()));
    rig.tick(Tick::Weaker);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Done, "{:?}", rig.error());
}

#[test]
fn the_weekly_backup_is_due_after_seven_days_without_one() {
    let dir = crate::test_dir::TempDir::new();
    let folder = dir.path().join("saves");
    // No folder, no backup: due.
    assert!(app::backup_due(&folder, 1_000_000_000));
    std::fs::create_dir_all(&folder).unwrap();
    assert!(app::backup_due(&folder, 1_000_000_000));
    // Another kind of file does not count.
    std::fs::write(folder.join("notes.txt"), b"x").unwrap();
    assert!(app::backup_due(&folder, 1_000_000_000));
    let file = folder.join("patina-vault-20250101-000000.pvault");
    std::fs::write(&file, b"x").unwrap();
    let modified = std::fs::metadata(&file).unwrap().modified().unwrap();
    let at = modified
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert!(!app::backup_due(&folder, at + 6 * 86_400));
    assert!(app::backup_due(&folder, at + 7 * 86_400));
}

#[test]
fn a_backup_folder_that_cannot_be_read_is_not_due_again_and_again() {
    use std::os::unix::fs::PermissionsExt;
    // A folder without rights does not stop root.
    // SAFETY: geteuid has no arguments and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let dir = crate::test_dir::TempDir::new();
    let folder = dir.path().join("saves");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o300)).unwrap();
    let due = app::backup_due(&folder, 1_000_000_000);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!due);
}

#[test]
fn the_app_writes_the_weekly_backup_once_and_looks_again_only_every_ten_minutes() {
    let mut rig = Rig::new();
    rig.make_vault();
    let folder = rig.dir.path().join("saves");
    let mut settings = rig.app.settings.clone();
    settings.secrets.backup_dir = folder.to_str().unwrap().to_owned();
    settings.secrets.backup_weekly = true;
    let _ = rig.app.update(Message::SettingsChanged(Box::new(settings)));
    let _ = rig.app.secrets_dialogs_tick();
    assert_eq!(
        backups_in(&folder).len(),
        1,
        "the first one is written at once"
    );
    // The second tick, a second later: the folder is not looked at again.
    let _ = rig.app.secrets_dialogs_tick();
    assert_eq!(backups_in(&folder).len(), 1);
    // Weekly off: nothing at all.
    rig.app.secrets_ui.backup_checked = None;
    let mut settings = rig.app.settings.clone();
    settings.secrets.backup_weekly = false;
    settings.secrets.backup_dir = folder.join("other").to_str().unwrap().to_owned();
    let _ = rig.app.update(Message::SettingsChanged(Box::new(settings)));
    let _ = rig.app.secrets_dialogs_tick();
    assert!(!folder.join("other").exists());
}

// ----- the vault of 3.0 -----------------------------------------------------------------------

#[test]
fn a_vault_of_3_0_is_asked_about_once_and_declining_leaves_the_old_file_alone() {
    let (mut rig, old) = Rig::with_legacy();
    let before = std::fs::read(&old).unwrap();
    // The question came up with the page; the toast said it before.
    assert_eq!(rig.dialogs().form.kind, Some(Open::Migrate));
    assert!(rig.shown().legacy.is_some());
    assert!(rig.app.w.toast.is_some());
    // Declining closes it, changes nothing, and it does not come back by itself.
    rig.msg(Msg::Cancel);
    assert!(!rig.dialogs().is_open());
    let _ = rig.app.update(Message::Settings(SettingsMessage::Select(
        Category::General,
    )));
    let _ = rig.app.update(Message::Settings(SettingsMessage::Select(
        Category::Secrets,
    )));
    assert!(!rig.dialogs().is_open());
    assert_eq!(std::fs::read(&old).unwrap(), before);
    assert!(!rig.app.secrets.exists());
    assert!(rig.shown().legacy.is_some(), "the banner stays");
    assert!(rig.dialogs().banner(rig.shown()).is_some());
    // The banner leads to the same dialog.
    rig.open(Open::Migrate);
    assert_eq!(rig.dialogs().form.kind, Some(Open::Migrate));
}

#[test]
fn a_damaged_vault_of_3_0_is_told_by_a_toast_asks_no_question_and_cannot_be_taken_over() {
    let (mut rig, old) = Rig::with_damaged_legacy();
    let before = std::fs::read(&old).unwrap();
    assert!(rig.app.w.toast.is_some());
    assert!(!rig.dialogs().is_open(), "there is nothing to take over");
    assert_eq!(rig.shown().phase, Phase::Unreadable);
    assert!(rig.shown().legacy.is_none());
    rig.open(Open::Migrate);
    rig.input(Field::Password, PASSWORD);
    rig.msg(Msg::Submit);
    assert!(!rig.app.secrets.is_unlocked());
    assert!(!rig.app.secrets.path().unwrap().exists());
    assert_eq!(std::fs::read(&old).unwrap(), before);
    // No copy was made of a file that is not a vault.
    let names: Vec<_> = std::fs::read_dir(rig.dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(
        names
            .iter()
            .all(|name| !name.to_string_lossy().contains("vor-3.1")),
        "{names:?}"
    );
}

#[test]
fn taking_over_a_vault_of_3_0_keeps_a_copy_and_shows_the_new_code() {
    let (mut rig, old) = Rig::with_legacy();
    let before = std::fs::read(&old).unwrap();
    rig.msg(Msg::Submit);
    assert_eq!(rig.error(), Some(tr("Type the password of the old vault.")));
    rig.input(Field::Password, "wrong horse battery");
    rig.msg(Msg::Submit);
    assert!(rig.error().is_some(), "a wrong password is told");
    assert!(
        rig.dialogs().form.password.is_empty(),
        "the wrong password is wiped from the field"
    );
    assert!(!rig.app.secrets.exists(), "nothing was made");
    rig.input(Field::Password, PASSWORD);
    rig.msg(Msg::Submit);
    assert!(rig.app.secrets.is_unlocked(), "{:?}", rig.error());
    assert_eq!(rig.names(), ["db"]);
    assert_eq!(
        rig.step(),
        Step::Code,
        "a recovery code comes with the new vault"
    );
    assert!(rig.shown().import_backup.is_some());
    assert_eq!(
        std::fs::read(&old).unwrap(),
        before,
        "the old file is untouched"
    );
    let copy = rig.shown().import_backup.clone().unwrap();
    assert_eq!(std::fs::read(copy).unwrap(), before);
    assert!(rig.shown().legacy.is_none(), "no banner any more");
    // The code step names the copy.
    crate::present_view::start_recording();
    let _ = rig.dialogs().view(rig.shown(), 900.0);
    let seen = crate::present_view::take_shown().join("\n");
    assert!(seen.contains("The copy of the old vault"), "{seen}");
    assert!(rig.dialogs().form.password.is_empty());
}

// ----- presentation mode ----------------------------------------------------------------------

fn masker() -> std::rc::Rc<crate::present::Masker> {
    std::rc::Rc::new(crate::present::Masker::new(
        &crate::modules::case::evidence::redact::Category::ALL,
        &[],
        vec![],
        vec![],
    ))
}

#[test]
fn the_recovery_code_and_the_passwords_are_never_in_what_a_picture_shows() {
    let mut rig = Rig::new();
    rig.open(Open::Create);
    rig.input(Field::Password, PASSWORD);
    rig.input(Field::Repeat, PASSWORD);
    rig.tick(Tick::Understood);
    // The form with passwords typed, presentation mode off and on.
    for on in [false, true] {
        crate::present_view::set(on.then(masker));
        crate::present_view::start_recording();
        let _ = rig.dialogs().view(rig.shown(), 900.0);
        let seen = crate::present_view::take_shown().join("\n");
        assert!(!seen.contains(PASSWORD), "on={on}: {seen}");
    }
    crate::present_view::set(None);
    rig.msg(Msg::Submit);
    assert_eq!(rig.step(), Step::Code);
    let code = rig.code();
    let groups: Vec<String> = code.split('-').map(str::to_owned).collect();
    // Off: the code is there to be written down.
    crate::present_view::start_recording();
    let _ = rig.dialogs().view(rig.shown(), 900.0);
    let seen = crate::present_view::take_shown();
    assert!(seen.iter().any(|text| *text == groups[0]), "{seen:?}");
    // On: dots, whatever the masking knows.
    crate::present_view::set(Some(masker()));
    crate::present_view::start_recording();
    let _ = rig.dialogs().view(rig.shown(), 900.0);
    let seen = crate::present_view::take_shown();
    crate::present_view::set(None);
    for group in &groups {
        assert!(
            !seen.iter().any(|text| text.contains(group.as_str())),
            "{group}"
        );
    }
    assert!(seen.iter().any(|text| text == "••••"));
    // The check asks for groups: those fields are dots too.
    rig.tick(Tick::Stored);
    rig.msg(Msg::Submit);
    rig.input(Field::GroupA, &groups[0]);
    crate::present_view::start_recording();
    let _ = rig.dialogs().view(rig.shown(), 900.0);
    let seen = crate::present_view::take_shown().join("\n");
    assert!(!seen.contains(groups[0].as_str()), "{seen}");
}

#[test]
fn the_debug_text_of_the_form_names_no_secret() {
    let mut rig = Rig::new();
    rig.open(Open::Create);
    rig.input(Field::Password, PASSWORD);
    let text = format!("{:?} {:?}", rig.dialogs(), rig.dialogs().form);
    assert!(!text.contains(PASSWORD), "{text}");
}

// ----- the keyboard ---------------------------------------------------------------------------

fn escape(app: &mut App) {
    let _ = app.dialog_key(&Key::Named(Named::Escape), Modifiers::empty(), None);
}

#[test]
fn escape_cancels_the_dialog_and_the_settings_below_stay() {
    let mut rig = Rig::new();
    rig.open(Open::Create);
    rig.input(Field::Password, PASSWORD);
    escape(&mut rig.app);
    assert!(!rig.dialogs().is_open());
    assert!(rig.dialogs().form.password.is_empty());
    assert!(rig.app.settings_dialog.is_some(), "the settings stay");
    // A second Escape is the settings' own.
    escape(&mut rig.app);
    assert!(rig.app.settings_dialog.is_none());
}

#[test]
fn while_a_dialog_is_open_only_its_controls_are_stops_of_the_keyboard_focus() {
    let mut rig = Rig::new();
    let settings = rig.app.settings.clone();
    let keymap = rig.app.keymap.clone();
    let stops = |rig: &Rig| {
        rig.app
            .settings_dialog
            .as_ref()
            .unwrap()
            .rebuild(&settings, &keymap);
        crate::focus::slots(Scope::Settings)
    };
    let page_only = stops(&rig);
    assert!(
        page_only.iter().any(|slot| slot.enabled),
        "the page has stops"
    );
    rig.open(Open::Create);
    let slots = stops(&rig);
    let enabled: Vec<usize> = (0..slots.len()).filter(|&i| slots[i].enabled).collect();
    assert!(!enabled.is_empty());
    // They are the last registered ones, all after the controls of the page.
    let first = enabled[0];
    assert!(first >= page_only.len(), "{first} < {}", page_only.len());
    assert!(slots[..first]
        .iter()
        .all(|slot| !slot.enabled && !slot.tab_stop));
    // Tab starts in the dialog.
    let tab_stops: Vec<usize> = (0..slots.len()).filter(|&i| slots[i].tab_stop).collect();
    assert!(!tab_stops.is_empty() && tab_stops.iter().all(|i| *i >= first));
    // Closing it gives the page its stops back.
    rig.msg(Msg::Cancel);
    let back = stops(&rig);
    assert!(back.iter().any(|slot| slot.enabled && slot.tab_stop));
    assert_eq!(back.len(), page_only.len());
}

// ----- the German texts -------------------------------------------------------------------------

#[test]
fn every_text_of_the_dialogs_has_a_german_one() {
    crate::i18n::tests::assert_translated(include_str!("mod.rs"));
    crate::i18n::tests::assert_translated(include_str!("view.rs"));
    crate::i18n::tests::assert_translated(include_str!("widgets.rs"));
    crate::i18n::tests::assert_translated(include_str!("app.rs"));
}

#[test]
fn the_dialogs_build_in_both_languages() {
    for lang in [Lang::En, Lang::De] {
        let mut rig = Rig::new();
        rig.make_vault();
        for kind in [
            Open::Create,
            Open::Params,
            Open::NewKey,
            Open::Password,
            Open::Factors,
            Open::Recovery,
            Open::Backup,
            Open::Restore,
            Open::Migrate,
        ] {
            rig.open(kind);
            // (Making the app sets the language from its settings.)
            set_language(lang);
            crate::present_view::start_recording();
            let _ = rig.dialogs().view(rig.shown(), 900.0);
            let seen = crate::present_view::take_shown();
            assert!(!seen.is_empty(), "{kind:?}");
            let title = match kind {
                Open::Create => "Create vault",
                Open::Params => "Change parameters",
                Open::NewKey => "New cipher or new key",
                Open::Password => "Change password",
                Open::Factors => "Security keys and key files",
                Open::Recovery => "New recovery code",
                Open::Backup => "Backup",
                Open::Restore => "Restore a backup",
                Open::Migrate => "Take over the existing vault?",
            };
            // ("Backup" is the German word too.)
            if lang == Lang::De && kind != Open::Backup {
                assert_ne!(tr(title), title, "{kind:?} has no German title");
                assert!(!seen.iter().any(|text| text == title), "{kind:?}: {seen:?}");
            }
            rig.msg(Msg::Cancel);
        }
        set_language(Lang::En);
    }
}

#[test]
fn the_german_decimal_comma_and_the_levels_read_right() {
    set_language(Lang::De);
    assert_eq!(widgets::seconds_text(Duration::from_millis(850)), "≈ 0,9 s");
    set_language(Lang::En);
    assert_eq!(widgets::seconds_text(Duration::from_millis(850)), "≈ 0.9 s");
    assert_eq!(widgets::memory_text(1024 * 1024), "1 GiB");
    assert_eq!(widgets::memory_text(256 * 1024), "256 MiB");
    assert_eq!(Level::of(Level::Maximum.params().unwrap()), Level::Maximum);
    assert_eq!(
        Level::of(KdfParams {
            mem_kib: 123,
            passes: 9,
            lanes: 1
        }),
        Level::Custom
    );
}

#[test]
fn the_strength_bar_says_too_short_weak_and_strong() {
    assert!(strength("").is_none());
    assert_eq!(
        strength("abc").unwrap().1,
        tr("Too short: at least 8 characters.")
    );
    let (weak, _) = strength("password1").unwrap();
    let (strong, words) = strength("correct horse battery staple 7 ✓").unwrap();
    assert!(strong > weak);
    assert!(words.starts_with("Strong"), "{words}");
}

#[test]
fn a_vault_that_locks_takes_what_was_typed_for_a_change_with_it() {
    let mut rig = Rig::new();
    rig.make_vault();
    rig.open(Open::Password);
    rig.input(Field::Current, PASSWORD);
    rig.app.secrets.lock();
    rig.app.secrets_page_refresh();
    assert!(!rig.dialogs().is_open(), "closed and wiped with the lock");
    assert!(rig.dialogs().form.current.is_empty());
    // Restore starts from a locked vault: it stays.
    rig.open(Open::Restore);
    rig.input(Field::File, "/x");
    rig.app.secrets_page_refresh();
    assert!(rig.dialogs().is_open());
}

// ----- pictures -----------------------------------------------------------------------------

/// Every dialog and step in both languages and both schemes, drawn with the software renderer
/// into `PATINA_SCREENS_DIR` (the fixed measured times of the tests stand in for real ones).
#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn dialog_pictures() {
    use crate::schemes::Scheme;
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let size = iced::Size::new(1240.0, 900.0);
    for (lang, l) in [(Lang::En, "en"), (Lang::De, "de")] {
        for (scheme, s) in [(Scheme::PatinaDark, "dark"), (Scheme::PatinaLight, "light")] {
            // `PATINA_VARIANTS=en-dark,de-light` limits the pictures.
            if std::env::var("PATINA_VARIANTS")
                .is_ok_and(|v| !v.split(',').any(|t| t == format!("{l}-{s}")))
            {
                continue;
            }
            let mut rig = Rig::new();
            rig.app.w.window_width = size.width;
            rig.app.w.window_height = size.height;
            let look = |rig: &mut Rig, name: &str| {
                crate::i18n::set_language(lang);
                crate::colors::set_scheme(scheme);
                rig.app.w.anims.settle(|_| true);
                crate::shots::shot(&rig.app, size, &dir, &format!("{l}-{s}-{name}"));
            };
            // Create vault: empty, filled with a security key, custom, then the code steps.
            rig.open(Open::Create);
            look(&mut rig, "create-01-empty");
            rig.input(Field::Password, "correct horse battery staple");
            rig.input(Field::Repeat, "correct horse battery staple");
            rig.msg(Msg::Factor(FactorPick::SecurityKey));
            rig.tick(Tick::Weekly);
            rig.input(Field::Dir, "/home/anna/backups");
            look(&mut rig, "create-02-filled");
            rig.msg(Msg::Level(Level::Custom));
            rig.msg(Msg::Factor(FactorPick::KeyFile));
            rig.msg(Msg::Submit);
            look(&mut rig, "create-03-custom-error");
            rig.msg(Msg::Level(Level::High));
            rig.msg(Msg::Factor(FactorPick::None));
            rig.tick(Tick::Understood);
            rig.msg(Msg::Submit);
            look(&mut rig, "create-04-code");
            rig.tick(Tick::Stored);
            rig.msg(Msg::Submit);
            look(&mut rig, "create-05-verify");
            rig.verify_code();
            look(&mut rig, "create-06-done");
            rig.msg(Msg::Submit);
            // The open vault: the other dialogs.
            rig.put("db", "Quince-47");
            rig.open(Open::Params);
            rig.msg(Msg::Level(Level::Standard));
            look(&mut rig, "params-lower");
            rig.msg(Msg::Cancel);
            rig.open(Open::NewKey);
            rig.input(Field::Current, "correct horse battery staple");
            rig.app.secrets_ui.working = Some(crate::modules::secrets::app::Working::Job);
            rig.app
                .secrets_ui
                .progress
                .set(crate::modules::secrets::vault2::Progress {
                    phase: crate::modules::secrets::vault2::Phase::Encrypt,
                    done: 7,
                    total: 20,
                });
            let _ = rig.app.secrets_dialogs_tick();
            look(&mut rig, "newkey-progress");
            rig.app.secrets_ui.working = None;
            rig.app.secrets_page_refresh();
            rig.msg(Msg::Cancel);
            rig.open(Open::Password);
            rig.input(Field::Password, "new horse battery staple");
            look(&mut rig, "password");
            rig.msg(Msg::Cancel);
            rig.open(Open::Factors);
            rig.msg(Msg::AddKey);
            look(&mut rig, "factors-one-key");
            rig.msg(Msg::Cancel);
            rig.open(Open::Recovery);
            look(&mut rig, "recovery");
            rig.msg(Msg::Cancel);
            rig.open(Open::Backup);
            rig.input(Field::Dir, "/home/anna/backups");
            look(&mut rig, "backup");
            rig.msg(Msg::ToRestore);
            rig.input(
                Field::File,
                "/home/anna/backups/patina-vault-20261201-100000.pvault",
            );
            look(&mut rig, "restore");
            rig.msg(Msg::Cancel);
            // The vault of 3.0.
            let (mut old, _) = Rig::with_legacy();
            old.app.w.window_width = size.width;
            old.app.w.window_height = size.height;
            look(&mut old, "migrate");
            old.msg(Msg::Cancel);
            look(&mut old, "migrate-banner-page");
        }
    }
    set_language(Lang::En);
    crate::colors::set_scheme(crate::schemes::Scheme::PatinaDark);
}
