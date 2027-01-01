// SPDX-License-Identifier: GPL-3.0-or-later
//! The Secrets page through the whole application: every state of the page is built in both
//! languages and widths, the flows (unlock, lock, reveal by level, rename, rotate) run with a
//! security key and a clock in memory, and presentation mode is checked on what is drawn.
//! Nothing waits for real time and nothing talks to the desktop.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::dialogs::{FactorPick, Field as DField, Msg as DMsg, Open, Tick};
use crate::focus::{self, Scope};
use crate::i18n::{set_language, tr, Lang};
use crate::keymap::Keymap;
use crate::modules::secrets::session::testing::fake_key::FakeKey;
use crate::modules::secrets::settings::{
    Field, Msg, Phase, Request, State, Typed, PASSWORD_FIELD, REVEAL,
};
use crate::modules::secrets::vault::{Approval, NewEntry, SecretName, SecretValue};
use crate::settings_ui::{Category, Message as SettingsMessage};
use crate::{App, Message};

const PASSWORD: &str = "correct horse battery";

struct Rig {
    app: App,
    _dir: crate::test_dir::TempDir,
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
        Rig { app, _dir: dir }
    }

    /// The page with the files of `setup` in place (it gets the folder; the vault of 3.1 is
    /// `admin/vault2`, the one of 3.0 `admin/vault`).
    fn with_files(setup: impl FnOnce(&std::path::Path)) -> Rig {
        let dir = crate::test_dir::TempDir::new();
        std::fs::create_dir(dir.path().join("admin")).unwrap();
        setup(&dir.path().join("admin"));
        let mut app = crate::test_env::app();
        app.secrets = crate::modules::secrets::session::Secrets::new(Some(
            dir.path().join("admin").join("vault2"),
        ))
        .with_legacy(Some(dir.path().join("admin").join("vault")));
        app.secrets_ui.inline = Some(Arc::new(FakeKey::new(7)));
        app.open_settings();
        let _ = app.update(Message::Settings(SettingsMessage::Select(
            Category::Secrets,
        )));
        Rig { app, _dir: dir }
    }

    fn page(&self) -> &State {
        &self.app.settings_dialog.as_ref().unwrap().secrets
    }

    /// Shows another page of the password manager.
    fn show(&mut self, page: Category) {
        let _ = self
            .app
            .update(Message::Settings(SettingsMessage::Select(page)));
    }

    fn msg(&mut self, msg: Msg) {
        let _ = self
            .app
            .update(Message::Settings(SettingsMessage::Secrets(msg)));
    }

    fn dialog(&mut self, msg: DMsg) {
        self.msg(Msg::Dialog(msg));
    }

    fn typed(&mut self, field: Field, text: &str) {
        self.msg(Msg::Input(field, Typed::new(text.to_owned())));
    }

    /// A vault with `PASSWORD` through the dialog; `key`: with a security key (the fake one).
    fn make_vault(&mut self, key: bool) {
        self.dialog(DMsg::Open(Open::Create));
        if key {
            self.dialog(DMsg::Factor(FactorPick::SecurityKey));
        }
        self.dialog(DMsg::Input(
            DField::Password,
            Typed::new(PASSWORD.to_owned()),
        ));
        self.dialog(DMsg::Input(DField::Repeat, Typed::new(PASSWORD.to_owned())));
        self.dialog(DMsg::Tick(Tick::Recovery, false));
        self.dialog(DMsg::Tick(Tick::Understood, true));
        self.dialog(DMsg::Submit);
        if self.page().dialogs.is_open() {
            self.dialog(DMsg::Submit);
        }
        assert!(self.app.secrets.is_unlocked());
    }

    fn put(
        &mut self,
        name: &str,
        value: &str,
        user: Option<&str>,
        approval: Approval,
        used: &[&str],
    ) {
        self.app
            .secrets
            .vault_mut()
            .unwrap()
            .put(
                SecretName::new(name).unwrap(),
                NewEntry {
                    value: SecretValue::new(value.as_bytes()),
                    user: user.map(str::to_owned),
                    note: String::new(),
                    approval,
                    used_in: used.iter().map(|place| (*place).to_owned()).collect(),
                },
            )
            .unwrap();
        self.app.secrets_page_refresh();
    }

    fn lock(&mut self) {
        assert!(self.app.secrets.lock());
        self.app.secrets_page_refresh();
    }

    /// The text the page draws (what a picture would show).
    fn seen(&self, wide: bool) -> Vec<String> {
        let dialog = self.app.settings_dialog.as_ref().unwrap();
        crate::present_view::start_recording();
        if wide {
            dialog.rebuild_wide(&self.app.settings, &Keymap::default());
        } else {
            dialog.rebuild(&self.app.settings, &Keymap::default());
        }
        crate::present_view::take_shown()
    }

    fn says(&self, text: &str) -> bool {
        self.seen(false).iter().any(|seen| seen.contains(text))
    }
}

fn masker() -> std::rc::Rc<crate::present::Masker> {
    std::rc::Rc::new(crate::present::Masker::new(
        &crate::modules::case::evidence::redact::Category::ALL,
        &[],
        vec!["db.example.com".to_owned()],
        vec!["admin".to_owned()],
    ))
}

// ----- every state ----------------------------------------------------------------------------

#[test]
fn every_state_of_the_page_builds_in_both_languages_and_widths() {
    for lang in [Lang::En, Lang::De] {
        for wide in [false, true] {
            let mut rig = Rig::new();
            set_language(lang);
            // No vault.
            assert_eq!(rig.page().shown.phase, Phase::NoVault);
            assert!(!rig.seen(wide).is_empty());
            rig.make_vault(false);
            rig.put(
                "db",
                "Quince-47",
                Some("admin"),
                Approval::Confirm,
                &["admin@db.example.com"],
            );
            rig.put("api", "Tamarind-99", None, Approval::Free, &[]);
            set_language(lang);
            assert!(!rig.seen(wide).is_empty());
            // The "…" menu, the questions, the editor and the generator.
            rig.msg(Msg::Menu("db".into()));
            assert!(!rig.seen(wide).is_empty());
            rig.msg(Msg::StartRename("db".into()));
            assert!(!rig.seen(wide).is_empty());
            rig.msg(Msg::CancelRename);
            rig.msg(Msg::AskDelete("db".into()));
            assert!(!rig.seen(wide).is_empty());
            rig.msg(Msg::CancelDelete);
            rig.msg(Msg::Reveal("db".into()));
            assert!(!rig.seen(wide).is_empty());
            rig.msg(Msg::CancelReveal);
            rig.msg(Msg::Reveal("api".into()));
            assert!(!rig.seen(wide).is_empty());
            rig.msg(Msg::New);
            rig.msg(Msg::Extras(super::extras::Msg::GenOpen));
            assert!(!rig.seen(wide).is_empty());
            rig.msg(Msg::Extras(super::extras::Msg::GenClose));
            rig.msg(Msg::CancelEdit);
            rig.msg(Msg::Sources(
                crate::modules::secrets::sources::page::Msg::OpenAdd,
            ));
            assert!(!rig.seen(wide).is_empty());
            // Locked.
            rig.lock();
            set_language(lang);
            let seen = rig.seen(wide);
            assert!(!seen.is_empty());
            rig.msg(Msg::Options(true));
            assert!(!rig.seen(wide).is_empty());
            if lang == Lang::De {
                let seen = rig.seen(wide).join("\n");
                assert!(!seen.contains("Unlock the vault"), "{seen}");
                assert!(seen.contains("Tresor entsperren"), "{seen}");
            }
        }
    }
    set_language(Lang::En);
}

#[test]
fn the_page_says_where_the_vault_stands_and_offers_lock_only_when_it_is_open() {
    let mut rig = Rig::new();
    let header = |rig: &Rig| {
        crate::present_view::start_recording();
        let element = super::page::header_action(rig.page());
        let seen = crate::present_view::take_shown().join("\n");
        (element.is_some(), seen)
    };
    let (some, seen) = header(&rig);
    assert!(some && seen.contains("No vault yet"), "{seen}");
    rig.make_vault(false);
    let (_, seen) = header(&rig);
    assert!(seen.contains("Vault unlocked"), "{seen}");
    assert!(seen.contains("locks in"), "{seen}");
    assert!(seen.contains("Lock"), "{seen}");
    rig.lock();
    let (_, seen) = header(&rig);
    assert!(seen.contains("Vault locked"), "{seen}");
    assert!(!seen.contains("locks in"), "{seen}");
}

#[test]
fn the_protection_bar_tells_the_truth_about_the_vault() {
    let mut rig = Rig::new();
    rig.make_vault(true);
    let seen = rig.seen(false).join("\n");
    assert!(seen.contains("Argon2id"), "{seen}");
    assert!(seen.contains("XChaCha20-Poly1305"), "{seen}");
    assert!(seen.contains("Security key"), "{seen}");
    assert!(seen.contains("No recovery code"), "{seen}");
    assert!(
        seen.contains("Quantum-resistant symmetric encryption"),
        "{seen}"
    );
    assert!(seen.contains("Change parameters"), "{seen}");
}

#[test]
fn the_protection_bar_warns_when_the_key_is_not_fully_protected_in_memory() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    assert!(!rig.says("could not be fully protected in memory"));
    rig.app
        .settings_dialog
        .as_mut()
        .unwrap()
        .secrets
        .shown
        .info
        .memory_weak = true;
    assert!(rig.says("could not be fully protected in memory"));
}

// ----- a vault file that cannot be read -------------------------------------------------------

/// A vault of 3.0 whose header is damaged.
fn damaged_legacy(dir: &std::path::Path) {
    let path = dir.join("vault");
    drop(crate::modules::secrets::vault::test_vault(&path));
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[..16].fill(0x55);
    std::fs::write(&path, bytes).unwrap();
}

#[test]
fn a_damaged_vault_of_3_0_is_a_notice_with_the_path_not_the_no_vault_page() {
    let mut rig = Rig::with_files(damaged_legacy);
    let path = rig.app.secrets.legacy_path().unwrap().display().to_string();
    let before = std::fs::read(&path).unwrap();
    assert_eq!(rig.page().shown.phase, Phase::Unreadable);
    let unreadable = rig.page().shown.unreadable.clone().unwrap();
    assert_eq!(
        (unreadable.path.as_str(), unreadable.legacy),
        (path.as_str(), true)
    );
    for wide in [false, true] {
        let seen = rig.seen(wide).join("\n");
        assert!(
            seen.contains("Vault found, but it cannot be read"),
            "{seen}"
        );
        assert!(seen.contains(&path), "{seen}");
        assert!(seen.contains("Create a new vault"), "{seen}");
        assert!(!seen.contains("No vault yet"), "{seen}");
        assert!(!seen.contains("Create vault …"), "{seen}");
        assert!(!seen.contains("Take over"), "{seen}");
    }
    let (some, seen) = {
        crate::present_view::start_recording();
        let element = super::page::header_action(rig.page());
        (
            element.is_some(),
            crate::present_view::take_shown().join("\n"),
        )
    };
    assert!(some && seen.contains("Vault not readable"), "{seen}");
    // A new vault goes next to it; the damaged file stays as it was.
    rig.make_vault(false);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(rig.app.secrets.path().unwrap().exists());
}

#[test]
fn a_damaged_vault_of_3_1_is_a_notice_that_offers_no_new_vault_and_changes_nothing() {
    let mut rig =
        Rig::with_files(|dir| std::fs::write(dir.join("vault2"), b"PTNAVLT\0cut off").unwrap());
    let path = rig.app.secrets.path().unwrap().to_path_buf();
    assert_eq!(rig.page().shown.phase, Phase::Unreadable);
    let seen = rig.seen(false).join("\n");
    assert!(
        seen.contains("Vault found, but it cannot be read"),
        "{seen}"
    );
    assert!(seen.contains(&path.display().to_string()), "{seen}");
    assert!(seen.contains("Restore a backup"), "{seen}");
    assert!(!seen.contains("Create"), "{seen}");
    assert!(!seen.contains("No vault yet"), "{seen}");
    // Even a Create that gets through to the application (a key, a stale dialog) is refused.
    rig.dialog(DMsg::Open(Open::Create));
    rig.dialog(DMsg::Input(
        DField::Password,
        Typed::new(PASSWORD.to_owned()),
    ));
    rig.dialog(DMsg::Input(DField::Repeat, Typed::new(PASSWORD.to_owned())));
    rig.dialog(DMsg::Tick(Tick::Recovery, false));
    rig.dialog(DMsg::Tick(Tick::Understood, true));
    rig.dialog(DMsg::Submit);
    assert_eq!(std::fs::read(&path).unwrap(), b"PTNAVLT\0cut off");
    assert!(!rig.app.secrets.is_unlocked());
    assert_eq!(rig.page().shown.phase, Phase::Unreadable);
    let (text, error) = rig.page().result.clone().expect("the refusal is told");
    assert!(error && text.contains("exists already"), "{text}");
}

#[test]
fn every_kind_of_unreadable_file_shows_the_notice_and_the_good_state_comes_back() {
    use std::os::unix::fs::PermissionsExt;
    for kind in ["empty", "folder", "unreadable", "link"] {
        // SAFETY: `geteuid` has no preconditions and cannot fail.
        if kind == "unreadable" && unsafe { libc::geteuid() } == 0 {
            continue;
        }
        let mut rig = Rig::with_files(|dir| {
            let path = dir.join("vault2");
            match kind {
                "empty" => std::fs::write(&path, b"").unwrap(),
                "folder" => std::fs::create_dir(&path).unwrap(),
                "link" => std::os::unix::fs::symlink(dir.join("nowhere"), &path).unwrap(),
                _ => {
                    std::fs::write(&path, b"x").unwrap();
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o0)).unwrap();
                }
            }
        });
        assert_eq!(rig.page().shown.phase, Phase::Unreadable, "{kind}");
        assert!(rig.says("Vault found, but it cannot be read"), "{kind}");
        assert!(!rig.says("No vault yet"), "{kind}");
        // A good vault in its place is an ordinary locked vault.
        let path = rig.app.secrets.path().unwrap().to_path_buf();
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        if std::fs::symlink_metadata(&path).unwrap().is_dir() {
            std::fs::remove_dir(&path).unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
        drop(crate::modules::secrets::session::testing::create(
            &path, PASSWORD,
        ));
        rig.app.secrets_page_refresh();
        assert_eq!(rig.page().shown.phase, Phase::Locked, "{kind}");
        assert!(rig.page().shown.unreadable.is_none());
    }
}

#[test]
fn the_notice_is_in_german_and_masks_the_path_in_presentation_mode() {
    let rig = Rig::with_files(damaged_legacy);
    let path = rig.app.secrets.legacy_path().unwrap().display().to_string();
    set_language(Lang::De);
    for wide in [false, true] {
        let seen = rig.seen(wide).join("\n");
        assert!(
            seen.contains("Tresor gefunden, aber nicht lesbar"),
            "{seen}"
        );
        assert!(seen.contains(&path), "{seen}");
        assert!(!seen.contains("Vault found"), "{seen}");
        assert!(!seen.contains("Noch kein Tresor"), "{seen}");
    }
    // The folder of the path is the user's name here: presentation mode masks it.
    crate::present_view::set(Some(masker()));
    let seen = rig.seen(false).join("\n");
    crate::present_view::set(None);
    set_language(Lang::En);
    assert!(
        seen.contains("Tresor gefunden, aber nicht lesbar"),
        "{seen}"
    );
    assert!(!seen.contains("/admin/"), "{seen}");
    assert!(!seen.contains(&path), "{seen}");
}

#[test]
fn a_vault_of_3_0_that_waits_is_named_in_the_pill_and_creating_is_only_the_secondary_choice() {
    let rig = Rig::with_files(|dir| {
        drop(crate::modules::secrets::vault::test_vault(
            &dir.join("vault"),
        ));
    });
    assert_eq!(rig.page().shown.phase, Phase::NoVault);
    assert!(rig.page().shown.legacy.is_some());
    for lang in [Lang::En, Lang::De] {
        set_language(lang);
        crate::present_view::start_recording();
        let element = super::page::header_action(rig.page());
        let pill = crate::present_view::take_shown().join("\n");
        assert!(element.is_some());
        let (pill_text, no_vault, create) = match lang {
            Lang::En => (
                "Vault of the earlier version found",
                "No vault yet",
                "Create vault …",
            ),
            Lang::De => (
                "Tresor der früheren Version gefunden",
                "Noch kein Tresor",
                "Tresor anlegen …",
            ),
        };
        assert!(pill.contains(pill_text), "{pill}");
        assert!(!pill.contains(no_vault), "{pill}");
        let seen = rig.seen(false).join("\n");
        assert!(!seen.contains(create) && !seen.contains(no_vault), "{seen}");
        // The banner (not in the recorded page text) has the secondary way, see the dialogs.
        assert!(rig.page().dialogs.banner(&rig.page().shown).is_some());
    }
    set_language(Lang::En);
    // Without a vault of 3.0 the ordinary page is back.
    let mut plain = Rig::new();
    assert!(plain.says("Create vault …"));
    plain.make_vault(false);
}

#[test]
fn after_a_failed_unlock_the_password_field_gets_the_keyboard_back() {
    use crate::modules::secrets::app::How;
    use crate::modules::secrets::settings::{PASSWORD_FIELD, RECOVERY_FIELD};
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.lock();
    // The notice with the reason shifts the form in the widget tree: the field is focused by id.
    assert_eq!(
        rig.app.secrets_refocus(How::Unlocked, true),
        Some(PASSWORD_FIELD)
    );
    rig.msg(Msg::Options(true));
    assert_eq!(
        rig.app.secrets_refocus(How::Unlocked, true),
        Some(RECOVERY_FIELD)
    );
    assert_eq!(rig.app.secrets_refocus(How::Unlocked, false), None);
    assert_eq!(rig.app.secrets_refocus(How::Created, true), None);
}

// ----- unlock and lock ------------------------------------------------------------------------

#[test]
fn a_wrong_password_says_so_and_the_field_is_wiped_the_right_one_opens() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.lock();
    assert_eq!(rig.page().shown.phase, Phase::Locked);
    assert!(rig.says("Vault password"));
    // Nothing typed: nothing happens.
    assert_eq!(rig.page().password.as_str(), "");
    rig.msg(Msg::Unlock);
    assert!(rig.page().busy.is_none());
    for (password, opens) in [("wrong password!", false), (PASSWORD, true)] {
        rig.typed(Field::Password, password);
        rig.msg(Msg::Unlock);
        assert!(rig.page().password.is_empty(), "the field is wiped at once");
        let path = rig.app.secrets.path().unwrap().to_path_buf();
        let result = crate::modules::secrets::app::unlock_job(
            &path,
            &crate::modules::secrets::vault::Password::new(password.as_bytes()),
            None,
        );
        let _ = rig
            .app
            .update(Message::Secrets(crate::modules::secrets::app::Msg::Opened(
                crate::modules::secrets::app::How::Unlocked,
                crate::modules::secrets::app::Handoff::new(result),
            )));
        assert_eq!(rig.app.secrets.is_unlocked(), opens);
        if !opens {
            assert!(
                rig.page().result.as_ref().is_some_and(|(_, error)| *error),
                "{:?}",
                rig.page().result
            );
            assert!(rig.page().busy.is_none(), "the form is free again");
        }
    }
    assert_eq!(rig.page().shown.phase, Phase::Unlocked);
}

#[test]
fn a_bad_recovery_code_is_refused_and_wiped_and_quick_unlock_needs_an_offer() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.lock();
    rig.msg(Msg::Options(true));
    rig.typed(Field::Recovery, "not-a-code");
    assert_eq!(rig.page().recovery.as_str(), "not-a-code");
    rig.msg(Msg::UnlockRecovery);
    assert!(rig.page().recovery.is_empty());
    assert!(rig.page().result.as_ref().is_some_and(|(_, error)| *error));
    assert!(!rig.app.secrets.is_unlocked());
    // No offer: the button does nothing.
    assert!(rig.page().shown.quick.is_none());
    rig.msg(Msg::QuickUnlock);
    assert!(rig.page().busy.is_none());
    // Closing the options wipes what was typed there.
    rig.typed(Field::Recovery, "abc");
    rig.msg(Msg::Options(false));
    assert!(rig.page().recovery.is_empty());
}

#[test]
fn lock_wipes_what_the_page_holds() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.put("api", "Tamarind-99", None, Approval::Free, &[]);
    rig.msg(Msg::Reveal("api".into()));
    assert!(rig.page().revealed.is_some());
    rig.msg(Msg::Edit("api".into()));
    assert!(rig.page().editor.is_some());
    rig.msg(Msg::Lock);
    assert_eq!(rig.page().shown.phase, Phase::Locked);
    assert!(rig.page().revealed.is_none());
    assert!(rig.page().editor.is_none());
    assert!(
        rig.page().shown.rows.is_empty(),
        "no name stays on a locked page"
    );
}

// ----- reveal by level ------------------------------------------------------------------------

#[test]
fn reveal_asks_by_the_level_hides_by_itself_and_never_shows_in_presentation_mode() {
    let mut rig = Rig::new();
    rig.make_vault(true);
    rig.show(Category::SecretsEntries);
    rig.put("free", "Quince-47", None, Approval::Free, &[]);
    rig.put("ask", "Pomelo-12", None, Approval::Confirm, &[]);
    rig.put("touch", "Medlar-88", None, Approval::ConfirmTouch, &[]);
    rig.put("never", "Rowan-31", None, Approval::Blocked, &[]);
    // Free: at once.
    rig.msg(Msg::Reveal("free".into()));
    assert_eq!(
        rig.page()
            .revealed
            .as_ref()
            .map(|shown| shown.value.as_str()),
        Some("Quince-47")
    );
    assert!(rig.seen(false).iter().any(|text| text == "Quince-47"));
    // The eye again hides it.
    rig.msg(Msg::Reveal("free".into()));
    assert!(rig.page().revealed.is_none());
    // Ask: the question first, "Cancel" drops it.
    rig.msg(Msg::Reveal("ask".into()));
    assert!(rig.page().revealed.is_none());
    assert_eq!(rig.page().reveal_ask.as_deref(), Some("ask"));
    assert!(rig.says("Show the value of"));
    rig.msg(Msg::CancelReveal);
    assert!(rig.page().reveal_ask.is_none());
    rig.msg(Msg::Reveal("ask".into()));
    rig.msg(Msg::ConfirmReveal);
    assert_eq!(
        rig.page()
            .revealed
            .as_ref()
            .map(|shown| shown.value.as_str()),
        Some("Pomelo-12")
    );
    // The value goes after its time.
    let now = Instant::now();
    assert!(rig
        .app
        .settings_dialog
        .as_mut()
        .unwrap()
        .secrets
        .expire(now));
    assert!(!rig
        .app
        .settings_dialog
        .as_mut()
        .unwrap()
        .secrets
        .expire(now + REVEAL + Duration::from_secs(1)));
    assert!(rig.page().revealed.is_none());
    // Blocked for scripts: the owner may still look, after the question.
    rig.msg(Msg::Reveal("never".into()));
    assert_eq!(rig.page().reveal_ask.as_deref(), Some("never"));
    rig.msg(Msg::CancelReveal);
    // Ask and touch: the key is touched (here the fake one answers), then the value shows.
    rig.msg(Msg::Reveal("touch".into()));
    assert!(rig.says("Touch your security key afterwards."));
    rig.msg(Msg::ConfirmReveal);
    assert_eq!(
        rig.page()
            .revealed
            .as_ref()
            .map(|shown| shown.value.as_str()),
        Some("Medlar-88"),
        "{:?}",
        rig.page().result
    );
    rig.msg(Msg::Reveal("touch".into()));
    // Presentation mode: no value, whatever the level.
    rig.app.present.on = true;
    rig.msg(Msg::Reveal("free".into()));
    assert!(rig.page().revealed.is_none());
    rig.app.present.on = false;
}

#[test]
fn a_secret_that_asks_for_a_touch_needs_a_key_in_the_vault() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.put("touch", "Medlar-88", None, Approval::ConfirmTouch, &[]);
    rig.msg(Msg::Reveal("touch".into()));
    rig.msg(Msg::ConfirmReveal);
    assert!(rig.page().revealed.is_none());
    assert_eq!(
        rig.page().result,
        Some((
            tr("This secret asks for a security key, but the vault has none.").to_owned(),
            true
        ))
    );
}

// ----- rename and rotate ----------------------------------------------------------------------

#[test]
fn rename_keeps_the_entry_and_refuses_a_taken_or_bad_name() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.put(
        "db",
        "Quince-47",
        Some("admin"),
        Approval::Confirm,
        &["admin@db.example.com"],
    );
    rig.put("api", "Tamarind-99", None, Approval::Free, &[]);
    rig.msg(Msg::StartRename("db".into()));
    // The same name: the form closes, nothing happens.
    rig.msg(Msg::Rename);
    assert!(rig.page().rename.is_none());
    rig.msg(Msg::StartRename("db".into()));
    for (to, says) in [("API", "A secret with this name exists already."), ("", "")] {
        rig.typed(Field::Rename, to);
        rig.msg(Msg::Rename);
        let error = rig
            .page()
            .rename
            .as_ref()
            .and_then(|rename| rename.error.clone());
        assert!(error.is_some(), "{to:?}");
        if !says.is_empty() {
            assert_eq!(error.as_deref(), Some(tr(says)));
        }
    }
    rig.typed(Field::Rename, "db-main");
    rig.msg(Msg::Rename);
    assert!(rig.page().rename.is_none(), "{:?}", rig.page().rename);
    let vault = rig.app.secrets.vault().unwrap();
    assert!(vault.get(&SecretName::new("db").unwrap()).is_none());
    let entry = vault.get(&SecretName::new("db-main").unwrap()).unwrap();
    assert_eq!(entry.value().as_str(), Some("Quince-47"));
    assert_eq!(entry.user(), Some("admin"));
    assert_eq!(entry.used_in(), ["admin@db.example.com".to_owned()]);
    assert_eq!(entry.approval(), Approval::Confirm);
    assert!(rig
        .page()
        .shown
        .rows
        .iter()
        .any(|row| row.name == "db-main"));
}

#[test]
fn rotate_opens_the_editor_with_a_new_value_and_saving_stores_it() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.show(Category::SecretsEntries);
    rig.put("api", "Tamarind-99", Some("svc"), Approval::Free, &[]);
    rig.msg(Msg::Rotate("api".into()));
    let editor = rig.page().editor.as_ref().expect("the editor");
    assert!(editor.rotated);
    let new = editor.value.as_str().to_owned();
    assert!(new.len() >= 16 && new != "Tamarind-99");
    assert_eq!(editor.original.as_deref(), Some("api"));
    assert!(rig.says("A new value."));
    // The old value stays until it is saved.
    let key = SecretName::new("api").unwrap();
    assert_eq!(
        rig.app
            .secrets
            .vault()
            .unwrap()
            .get(&key)
            .unwrap()
            .value()
            .as_str(),
        Some("Tamarind-99")
    );
    rig.msg(Msg::Save);
    assert!(rig.page().editor.is_none(), "{:?}", rig.page().editor);
    let entry = rig.app.secrets.vault().unwrap().get(&key).unwrap().clone();
    assert_eq!(entry.value().as_str(), Some(new.as_str()));
    assert_eq!(entry.user(), Some("svc"), "the rest stays");
}

// ----- the confirm bar ------------------------------------------------------------------------

#[test]
fn the_removal_of_a_keepass_file_waits_in_the_confirm_bar_with_its_own_line() {
    use crate::modules::secrets::sources::page::Msg as Sources;
    let message = SettingsMessage::Secrets(Msg::Sources(Sources::Remove(
        "kdbx:work".to_owned(),
        "work.kdbx".to_owned(),
    )));
    let row =
        crate::settings_save::stage_label(Category::SecretsEntries, &message).expect("a line");
    assert!(row.label.contains("work.kdbx"), "{}", row.label);
    // Only on this page.
    assert!(crate::settings_save::stage_label(Category::Hosts, &message).is_none());
    // Other steps of the sources do not wait.
    for other in [Sources::Refresh, Sources::Lock("kdbx:work".to_owned())] {
        let message = SettingsMessage::Secrets(Msg::Sources(other));
        assert!(crate::settings_save::stage_label(Category::SecretsEntries, &message).is_none());
    }
}

#[test]
fn the_level_for_scripts_waits_in_the_confirm_bar_until_apply_and_discard_drops_it() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.show(Category::SecretsScripts);
    let before = rig.app.settings.secrets.script_access;
    let set = |rig: &mut Rig, level: &str| {
        let _ = rig.app.update(Message::Settings(SettingsMessage::Item(
            crate::settings_app::items::Msg::Set(
                "secrets.script_access",
                patina_settings::Value::Text(level.to_owned()),
            ),
        )));
    };
    set(&mut rig, "blocked");
    let dialog = rig.app.settings_dialog.as_ref().unwrap();
    assert_eq!(dialog.pending.count(), 1);
    assert_eq!(
        rig.app.settings.secrets.script_access, before,
        "nothing yet"
    );
    // The page shows the staged value and says it is not applied yet.
    assert!(
        rig.says(tr("changed (not applied yet)")),
        "{:?}",
        rig.seen(false)
    );
    let _ = rig
        .app
        .update(Message::Settings(SettingsMessage::DiscardPending));
    assert_eq!(rig.app.settings_dialog.as_ref().unwrap().pending.count(), 0);
    assert_eq!(rig.app.settings.secrets.script_access, before);
    set(&mut rig, "blocked");
    let _ = rig
        .app
        .update(Message::Settings(SettingsMessage::ApplyPending));
    assert_eq!(rig.app.settings.secrets.script_access, Approval::Blocked);
}

// ----- the keyboard ---------------------------------------------------------------------------

#[test]
fn the_unlock_form_takes_the_keyboard_and_enter_submits() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.lock();
    let _ = rig.seen(false);
    let slots = focus::slots(Scope::Settings);
    let field = iced::widget::Id::new(PASSWORD_FIELD);
    assert!(
        slots
            .iter()
            .any(|slot| slot.enabled && slot.text.as_ref() == Some(&field)),
        "the password field is a stop"
    );
    // Enter in the field sends "Unlock" (the field's submit), which asks for the unlock.
    rig.typed(Field::Password, PASSWORD);
    let state = &mut rig.app.settings_dialog.as_mut().unwrap().secrets;
    assert_eq!(state.update(Msg::Unlock), Some(Request::Unlock));
}

#[test]
fn a_page_with_a_dialog_open_does_not_take_the_keys_of_the_page_below() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    let before = {
        let _ = rig.seen(false);
        focus::slots(Scope::Settings)
    };
    rig.dialog(DMsg::Open(Open::Params));
    let _ = rig.seen(false);
    let during = focus::slots(Scope::Settings);
    assert!(during.len() > before.len(), "the dialog adds stops");
    let disabled = during.iter().filter(|slot| !slot.enabled).count();
    assert!(
        disabled >= before.len() - 2,
        "{disabled} of {}",
        before.len()
    );
    rig.dialog(DMsg::Cancel);
    let _ = rig.seen(false);
    assert!(focus::slots(Scope::Settings)
        .iter()
        .all(|slot| slot.enabled));
}

// ----- presentation mode ----------------------------------------------------------------------

#[test]
fn presentation_mode_masks_names_users_places_and_what_is_typed() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.show(Category::SecretsEntries);
    rig.put(
        "db",
        "Quince-47",
        Some("admin"),
        Approval::Confirm,
        &["admin@db.example.com"],
    );
    rig.msg(Msg::Edit("db".into()));
    rig.msg(Msg::ShowValue(true));
    // Off: the user and the place are there.
    let seen = rig.seen(false).join("\n");
    assert!(seen.contains("admin@db.example.com"), "{seen}");
    crate::present_view::set(Some(masker()));
    let seen = rig.seen(false).join("\n");
    crate::present_view::set(None);
    assert!(!seen.contains("admin@db.example.com"), "{seen}");
    assert!(!seen.contains("db.example.com"), "{seen}");
    assert!(!seen.contains("Quince-47"), "the value stays dots: {seen}");
    // The password prompt: dots, whatever the masking knows.
    rig.msg(Msg::CancelEdit);
    rig.lock();
    rig.typed(Field::Password, PASSWORD);
    for on in [false, true] {
        crate::present_view::set(on.then(masker));
        let seen = rig.seen(false).join("\n");
        assert!(!seen.contains(PASSWORD), "on={on}: {seen}");
    }
    crate::present_view::set(None);
}

#[test]
fn what_the_page_holds_names_no_secret_in_its_debug_text() {
    let mut rig = Rig::new();
    rig.make_vault(false);
    rig.put("api", "Tamarind-99", None, Approval::Free, &[]);
    rig.msg(Msg::Edit("api".into()));
    rig.msg(Msg::Reveal("api".into()));
    rig.typed(Field::Password, PASSWORD);
    let text = format!("{:?}", rig.page());
    assert!(!text.contains("Tamarind-99"), "{text}");
    assert!(!text.contains(PASSWORD), "{text}");
}

#[test]
fn the_texts_of_the_page_are_in_german() {
    crate::i18n::tests::assert_translated(include_str!("page.rs"));
    crate::i18n::tests::assert_translated(include_str!("../settings.rs"));
}

/// The page in its states (no vault, locked, unlocked with the table, the menu, the editor,
/// a question), both languages and schemes, to look at:
/// `PATINA_SCREENS_DIR=… cargo test page_shots -- --ignored`.
#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn page_shots() {
    use crate::schemes::Scheme;
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let size = iced::Size::new(1360.0, 900.0);
    for (lang, l) in [(Lang::En, "en"), (Lang::De, "de")] {
        for (scheme, s) in [(Scheme::PatinaDark, "dark"), (Scheme::PatinaLight, "light")] {
            let mut rig = Rig::new();
            let shot = |rig: &mut Rig, name: &str| {
                set_language(lang);
                crate::colors::set_scheme(scheme);
                rig.app.w.window_width = size.width;
                rig.app.w.window_height = size.height;
                rig.app.w.anims.settle(|_| true);
                crate::shots::shot(&rig.app, size, &dir, &format!("{l}-{s}-{name}"));
            };
            shot(&mut rig, "no-vault");
            rig.make_vault(true);
            rig.put(
                "db-backup",
                "Quince-47",
                Some("admin"),
                Approval::Confirm,
                &["admin@db.example.com", "backup job"],
            );
            rig.put(
                "deploy-token",
                "Tamarind-99",
                Some("ci"),
                Approval::ConfirmTouch,
                &["deploy.sh"],
            );
            rig.put(
                "grafana",
                "Pomelo-12",
                Some("ops"),
                Approval::Free,
                &["grafana.example.net"],
            );
            rig.put("old-api", "Rowan-31", None, Approval::Blocked, &[]);
            shot(&mut rig, "unlocked");
            // A change of the level waits in the confirm bar.
            let _ = rig.app.update(Message::Settings(SettingsMessage::Item(
                crate::settings_app::items::Msg::Set(
                    "secrets.script_access",
                    patina_settings::Value::Text("free".to_owned()),
                ),
            )));
            shot(&mut rig, "staged");
            let _ = rig
                .app
                .update(Message::Settings(SettingsMessage::DiscardPending));
            rig.msg(Msg::Menu("db-backup".into()));
            shot(&mut rig, "menu");
            rig.msg(Msg::Reveal("grafana".into()));
            rig.msg(Msg::Reveal("deploy-token".into()));
            shot(&mut rig, "reveal");
            rig.msg(Msg::CancelReveal);
            rig.msg(Msg::Edit("db-backup".into()));
            shot(&mut rig, "editor");
            rig.msg(Msg::Extras(super::extras::Msg::GenOpen));
            shot(&mut rig, "generator");
            rig.msg(Msg::Extras(super::extras::Msg::GenClose));
            rig.msg(Msg::CancelEdit);
            rig.lock();
            shot(&mut rig, "locked");
            rig.msg(Msg::Options(true));
            shot(&mut rig, "locked-options");
        }
    }
    set_language(Lang::En);
    crate::colors::set_scheme(Scheme::PatinaDark);
}

/// The picture of the release notes (`assets/screenshots/release-<version>.png`): the unlocked
/// page as a user sees it with the defaults of a new vault. The test vault uses tiny Argon2id
/// parameters, so the protection chips are filled in by hand (preset High, a plausible unlock
/// time, a recovery code); no 1 GiB run happens here. The footer shows the config file under
/// `HOME`, so use a throwaway `HOME` (`mktemp -d`) with the config below it:
/// `H=$(mktemp -d); HOME=$H XDG_CONFIG_HOME=$H/.config XDG_DATA_HOME=$H/.local/share
/// XDG_STATE_HOME=$H/.local/state PATINA_RELEASE_SHOT_DIR=<dir> cargo test release_shot --
/// --ignored`. The PNG is about 180 KB; it must stay below 400 KB.
#[test]
#[ignore = "writes the release-notes picture to PATINA_RELEASE_SHOT_DIR"]
fn release_shot() {
    use crate::modules::secrets::vault2::{Cipher, Preset};
    let Some(dir) = std::env::var_os("PATINA_RELEASE_SHOT_DIR") else {
        eprintln!("PATINA_RELEASE_SHOT_DIR is not set: no picture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let size = iced::Size::new(1400.0, 1000.0);
    set_language(Lang::En);
    crate::colors::set_scheme(crate::schemes::Scheme::PatinaDark);
    let mut rig = Rig::new();
    rig.make_vault(true);
    for (name, value, user, approval, used) in [
        (
            "db-backup",
            "Quince-47",
            Some("backup"),
            Approval::Confirm,
            &["backup@db.example.com", "nightly backup job"][..],
        ),
        (
            "deploy-token",
            "Tamarind-99",
            Some("ci"),
            Approval::ConfirmTouch,
            &["deploy.sh"][..],
        ),
        (
            "grafana",
            "Pomelo-12",
            Some("ops"),
            Approval::Free,
            &["grafana.example.net"][..],
        ),
        (
            "registry-push",
            "Medlar-58",
            Some("builder"),
            Approval::Confirm,
            &["registry.example.net", "release.sh"][..],
        ),
        ("old-api", "Rowan-31", None, Approval::Blocked, &[][..]),
    ] {
        rig.put(name, value, user, approval, used);
    }
    let mut shown = rig.page().shown.clone();
    shown.info.kdf = Some(Preset::High.params(4));
    shown.info.cipher = Some(Cipher::XChaCha20Poly1305);
    shown.info.recovery = true;
    shown.info.unlock = Some(Duration::from_millis(1800));
    for factor in &mut shown.info.factors {
        factor.label = "YubiKey".to_owned();
    }
    rig.app
        .settings_dialog
        .as_mut()
        .unwrap()
        .secrets
        .show(shown);
    // A dialog size that ends the visible page after the "Health check" card: no card is cut
    // in half (the next one, "Access log", would be).
    rig.app.settings.general.settings_dialog = crate::config::DialogPlace {
        width: 1340,
        height: 922,
        x: 50,
        y: 50,
    };
    rig.app.w.window_width = size.width;
    rig.app.w.window_height = size.height;
    rig.app.w.anims.settle(|_| true);
    let name = format!("release-{}", env!("CARGO_PKG_VERSION"));
    crate::shots::shot(&rig.app, size, &dir, &name);
}

/// The picture of the release notes for the password manager table: the vault, a KeePass file
/// and Bitwarden in one table, one entry chosen; all entries are made up. It writes
/// `release-<version>-passwords.png`; `assets/screenshots/release-<version>.png` is a copy. The
/// footer shows the config file under `HOME`, so use a throwaway `HOME` (`mktemp -d`):
/// `H=$(mktemp -d); HOME=$H XDG_CONFIG_HOME=$H/.config XDG_DATA_HOME=$H/.local/share
/// XDG_STATE_HOME=$H/.local/state PATINA_RELEASE_SHOT_DIR=<dir> cargo test --bin patina
/// release_shot_passwords -- --ignored`. The PNG is about 175 KB; it must stay below 400 KB.
#[test]
#[ignore = "writes the release-notes picture to PATINA_RELEASE_SHOT_DIR"]
fn release_shot_passwords() {
    use super::table::{Key, Msg as TableMsg};
    use crate::modules::secrets::providers::{EntryRef, ProviderEntry};
    use crate::modules::secrets::sources::page::Want;
    use crate::modules::secrets::sources::tests::{add_source, FakeProvider};
    use crate::modules::secrets::sources::{vault_key_name, KdbxFile, SourceKind};
    let Some(dir) = std::env::var_os("PATINA_RELEASE_SHOT_DIR") else {
        eprintln!("PATINA_RELEASE_SHOT_DIR is not set: no picture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let size = iced::Size::new(1400.0, 1266.0);
    set_language(Lang::En);
    crate::colors::set_scheme(crate::schemes::Scheme::PatinaDark);
    let mut rig = Rig::new();
    rig.make_vault(true);
    for (name, user, approval, used) in [
        (
            "db-backup",
            "backup",
            Approval::Confirm,
            &["backup@db.example.com"][..],
        ),
        (
            "deploy-token",
            "ci",
            Approval::ConfirmTouch,
            &["deploy.sh"][..],
        ),
        (
            "grafana",
            "ops",
            Approval::Free,
            &["grafana.example.net"][..],
        ),
    ] {
        rig.put(name, "demo-value", Some(user), approval, used);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let entries = |list: &[(&str, &str, &str, &str, &str, i64, bool)]| -> Vec<ProviderEntry> {
        list.iter()
            .map(|(reference, name, user, url, group, days, otp)| {
                ProviderEntry::shown(EntryRef::new(*reference), name, user, url, group)
                    .with_otp(*otp)
                    .with_modified(Some(now - days * 86_400))
            })
            .collect()
    };
    let work = FakeProvider::with_entries(
        "kdbx:demo",
        "work.kdbx",
        entries(&[
            (
                "w1",
                "GitLab",
                "ops",
                "https://git.example.org",
                "Dev",
                3,
                true,
            ),
            (
                "w2",
                "Mail",
                "ops@example.org",
                "https://mail.example.org",
                "",
                40,
                false,
            ),
        ]),
    );
    rig.app.settings.secrets.kdbx_files = vec!["/home/demo/vaults/work.kdbx".into()];
    add_source(
        &mut rig.app,
        SourceKind::Kdbx,
        Some(KdbxFile {
            path: "/home/demo/vaults/work.kdbx".into(),
            key_file: None,
        }),
        work,
    );
    let bitwarden = FakeProvider::with_entries(
        "bitwarden",
        "Bitwarden",
        entries(&[
            (
                "b1",
                "GitHub",
                "octo-demo",
                "https://github.com",
                "",
                14,
                true,
            ),
            (
                "b2",
                "Registry",
                "builder",
                "https://registry.example.net",
                "",
                60,
                false,
            ),
        ]),
    );
    add_source(&mut rig.app, SourceKind::Bitwarden, None, bitwarden);
    // The KeePass file unlocks with the vault: its key is an own entry of the vault.
    rig.app
        .secrets
        .vault_mut()
        .unwrap()
        .put_own(
            vault_key_name("kdbx:demo").unwrap(),
            NewEntry {
                value: SecretValue::new(b"demo-key"),
                user: None,
                note: String::new(),
                approval: Approval::Blocked,
                used_in: Vec::new(),
            },
        )
        .unwrap();
    rig.app.secrets_page_refresh();
    rig.show(Category::SecretsEntries);
    let gitlab = Key::Entry("kdbx:demo".into(), "w1".into());
    rig.msg(Msg::Table(TableMsg::Select(gitlab.clone())));
    rig.app
        .settings_dialog
        .as_mut()
        .unwrap()
        .secrets
        .table
        .reveal(
            gitlab,
            Want::Otp,
            &SecretValue::new(b"492817"),
            Some(20),
            Instant::now(),
        );
    rig.app.settings.general.settings_dialog = crate::config::DialogPlace {
        width: 1340,
        height: 1211,
        x: 30,
        y: 30,
    };
    rig.app.w.window_width = size.width;
    rig.app.w.window_height = size.height;
    rig.app.w.anims.settle(|_| true);
    let name = format!("release-{}-passwords", env!("CARGO_PKG_VERSION"));
    crate::shots::shot(&rig.app, size, &dir, &name);
}
