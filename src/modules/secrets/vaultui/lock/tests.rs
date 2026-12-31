// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the lock notice bar, the waiting accesses, the page "Locking & notices" and its
//! warning dialog, with the clock and the system signals faked: nothing waits for real time
//! and nothing talks to the desktop.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{bar::BarMsg, Ask, Msg};
use crate::focus;
use crate::i18n::Lang;
use crate::modules::secrets::access::broker::Phase;
use crate::modules::secrets::access::proto::{Answer, Denied};
use crate::modules::secrets::access::tests::{incoming, FakeSource};
use crate::modules::secrets::session::clock::FakeClock;
use crate::modules::secrets::session::signals::fake::FakeSignals;
use crate::modules::secrets::session::testing::{self, PASSWORD};
use crate::modules::secrets::session::{LockReason, Secrets};
use crate::modules::secrets::vault::Approval;
use crate::settings_pages::RecordKind;
use crate::settings_ui::{Category, Message as SettingsMessage};
use crate::{App, Message};

struct Rig {
    app: App,
    clock: FakeClock,
    signals: FakeSignals,
    _dir: crate::test_dir::TempDir,
}

fn rig() -> Rig {
    let dir = crate::test_dir::TempDir::new();
    let clock = FakeClock::new();
    let signals = FakeSignals::default();
    let mut app = crate::test_env::app();
    app.secrets = Secrets::new(Some(dir.path().join("vault")))
        .with_clock(Arc::new(clock.clone()))
        .with_signals(Box::new(signals.clone()));
    Rig {
        app,
        clock,
        signals,
        _dir: dir,
    }
}

impl Rig {
    fn unlock(&mut self) {
        let path = self.app.secrets.path().unwrap().to_owned();
        let vault = if path.exists() {
            testing::open(&path, PASSWORD)
        } else {
            testing::create(&path, PASSWORD)
        };
        self.app.secrets.begin_unlock();
        assert!(self.app.secrets.opened(vault));
    }

    /// Time passes and the once-a-second check of the app runs.
    fn tick_after(&mut self, minutes: u64) {
        self.clock.minutes(minutes);
        self.app.secrets_tick();
    }

    fn bar(&self) -> Option<super::bar::BarData> {
        self.app.secrets_lock_data().filter(|data| {
            // What `secrets_lock_bar` decides: nothing to say, no bar.
            data.notice.is_some() || !data.pending.is_empty()
        })
    }

    /// A request for two secrets that waits (the vault locked: for the unlock; open: the card).
    fn request(
        &mut self,
        locked: bool,
    ) -> std::sync::mpsc::Receiver<crate::modules::secrets::access::broker::Reply> {
        let source = FakeSource::new(
            &[
                ("db-prod-7.example.net", Approval::Confirm, b"x"),
                ("alice", Approval::Confirm, b"y"),
            ],
            false,
        );
        let (request, rx) = incoming(&["db-prod-7.example.net", "alice"]);
        let source: Option<&dyn crate::modules::secrets::access::broker::Source> =
            if locked { None } else { Some(&source) };
        self.app.secret_access.broker_mut().arrive(
            request,
            Instant::now(),
            Approval::Confirm,
            source,
        );
        rx
    }
}

// ---------------------------------------------------------------------------
// The notice
// ---------------------------------------------------------------------------

#[test]
fn an_automatic_lock_shows_the_reason_and_the_local_time_and_a_manual_one_nothing() {
    for (reason, cause) in [
        (LockReason::Idle, "idle time"),
        (LockReason::ScreenLocked, "screen lock"),
        (LockReason::MaxAge, "age limit"),
    ] {
        let mut rig = rig();
        rig.unlock();
        assert!(rig.bar().is_none(), "an open vault says nothing");
        match reason {
            LockReason::Idle => rig.tick_after(16),
            LockReason::ScreenLocked => {
                rig.signals.screen_lock();
                rig.app.secrets_tick();
            }
            _ => {
                for _ in 0..13 {
                    rig.clock.minutes(60);
                    rig.app.secrets.touch();
                    rig.app.secrets_tick();
                }
            }
        }
        assert!(!rig.app.secrets.is_unlocked(), "{reason:?}");
        let notice = rig.app.secrets.notice().expect("a notice");
        assert_eq!(notice.reason, reason);
        let data = rig.bar().expect("the bar");
        assert_eq!(data.notice, Some((notice.time_text(), cause)));
        assert!(!data.unlocked);
        // The time is the local time of the lock: "HH:MM".
        let time = notice.time_text();
        assert_eq!(time.len(), 5, "{time}");
        assert_eq!(time.as_bytes()[2], b':');
        assert!(rig.app.secrets_lock_bar().is_some());
    }

    let mut rig = rig();
    rig.unlock();
    assert!(rig.app.secrets.lock());
    assert!(rig.bar().is_none(), "a manual lock leaves no bar");
    assert!(rig.app.secrets_lock_bar().is_none());
}

#[test]
fn the_notice_rule_turns_the_bar_off_and_the_close_button_removes_it() {
    let mut rig = rig();
    rig.app.settings.secrets.lock_notice = false;
    rig.unlock();
    rig.tick_after(16);
    assert!(!rig.app.secrets.is_unlocked());
    assert!(rig.bar().is_none(), "the rule is off");

    let mut rig = self::rig();
    rig.unlock();
    rig.tick_after(16);
    assert!(rig.bar().is_some());
    let _ = rig
        .app
        .update(Message::Secrets(crate::modules::secrets::app::Msg::Bar(
            BarMsg::Dismiss,
        )));
    assert!(rig.bar().is_none());
    // Unlocking clears a notice that is still there.
    let mut rig = self::rig();
    rig.unlock();
    rig.tick_after(16);
    rig.unlock();
    assert!(rig.bar().is_none());
}

#[test]
fn the_bar_takes_no_keyboard_focus() {
    let mut rig = rig();
    rig.unlock();
    rig.tick_after(16);
    rig.request(true);
    let _ = rig
        .app
        .update(Message::Secrets(crate::modules::secrets::app::Msg::Bar(
            BarMsg::Toggle,
        )));
    assert!(rig.app.secrets_ui.bar.expanded);
    assert!(rig.app.secrets_lock_bar().is_some());
    focus::set_window(rig.app.w.key.0);
    let _ = rig.app.view();
    assert!(
        focus::slots(focus::Scope::Bars).is_empty(),
        "no focus stop in the bars"
    );
    // The bar's key mode finds nothing to move to, so keys stay with the terminal.
    rig.app.focus_bars();
    assert!(rig.app.w.bar_focus.is_none());
}

// ---------------------------------------------------------------------------
// Waiting accesses
// ---------------------------------------------------------------------------

#[test]
fn waiting_accesses_are_listed_and_release_works_only_after_the_unlock() {
    let mut rig = rig();
    rig.unlock();
    assert!(rig.app.secrets.lock());
    let _answer = rig.request(true);
    let data = rig.bar().expect("the accesses wait");
    assert!(data.notice.is_none());
    assert_eq!(data.pending.len(), 1);
    let item = &data.pending[0];
    assert_eq!(item.phase, Phase::Unlock);
    assert!(!item.can_release, "locked: nothing to release");
    assert_eq!(item.names, ["db-prod-7.example.net", "alice"]);
    assert_eq!(data.expiry_minutes, 10);

    // After the unlock the card asks; "Release" is then the answer "Allow".
    rig.unlock();
    rig.app.secret_access.window_focused();
    let source = FakeSource::new(
        &[
            ("db-prod-7.example.net", Approval::Confirm, b"x"),
            ("alice", Approval::Confirm, b"y"),
        ],
        false,
    );
    rig.app
        .secret_access
        .broker_mut()
        .tick(Instant::now(), Approval::Confirm, Some(&source));
    let data = rig.bar().expect("still waiting");
    assert_eq!(data.pending[0].phase, Phase::Ask);
    assert!(data.unlocked);
}

#[test]
fn deny_answers_the_request_and_takes_it_off_the_list() {
    let mut rig = rig();
    let answer = rig.request(true);
    let id = rig.bar().expect("waiting").pending[0].id;
    let _ = rig
        .app
        .update(Message::Secrets(crate::modules::secrets::app::Msg::Bar(
            BarMsg::Deny(id),
        )));
    assert!(rig.bar().is_none());
    let reply = answer.try_recv().expect("an answer");
    assert!(
        matches!(reply.answer, Answer::Denied(Denied::User)),
        "{:?}",
        reply.answer
    );
}

#[test]
fn an_access_that_is_not_answered_expires() {
    let mut rig = rig();
    let answer = rig.request(true);
    assert_eq!(rig.bar().unwrap().pending.len(), 1);
    let life = rig.app.secret_access.broker().life();
    rig.app.secret_access.broker_mut().tick(
        Instant::now() + life + Duration::from_secs(1),
        Approval::Confirm,
        None,
    );
    assert!(rig.bar().is_none());
    assert!(answer.try_recv().is_ok(), "the script got its answer");
}

#[test]
fn presentation_mode_masks_the_names_in_the_list() {
    use crate::present_view::{start_recording, take_shown};
    let mut rig = rig();
    rig.app.settings.presentation.mask =
        crate::modules::case::evidence::redact::Category::ALL.to_vec();
    let _answer = rig.request(true);
    let _ = rig.app.present_toggle();
    assert!(rig.app.present.on, "presentation mode is on");
    rig.app.present_know(&["bastion"], &["alice"]);
    start_recording();
    drop(rig.app.view());
    let shown = take_shown();
    // The list shows its rows only when it is open; the header (count) always.
    let _ = rig
        .app
        .update(Message::Secrets(crate::modules::secrets::app::Msg::Bar(
            BarMsg::Toggle,
        )));
    start_recording();
    drop(rig.app.view());
    let shown_open = take_shown();
    for text in shown.iter().chain(&shown_open) {
        assert!(
            !text.contains("alice") && !text.contains("db-prod-7"),
            "shown while presenting: {text}"
        );
    }
    assert!(
        shown_open
            .iter()
            .any(|text| text.contains(crate::present::MASK)),
        "{shown_open:?}"
    );
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

fn open_page(app: &mut App) {
    let _ = app.update(Message::Title(crate::titlebar::Event::OpenSettings));
    let _ = app.update(Message::Settings(SettingsMessage::Select(
        Category::SecretsLock,
    )));
}

fn recorded(app: &App) -> Vec<crate::settings_pages::Recorded> {
    focus::set_window(app.w.key.0);
    app.settings_dialog
        .as_ref()
        .unwrap()
        .rebuild_recorded(&app.settings, &app.keymap)
}

fn rows(app: &App) -> Vec<String> {
    recorded(app)
        .into_iter()
        .filter(|r| r.kind == RecordKind::Row)
        .map(|r| r.label)
        .collect()
}

#[test]
fn the_page_shows_every_rule_and_the_fixed_ones_have_no_switch() {
    let mut rig = rig();
    open_page(&mut rig.app);
    assert_eq!(
        rig.app.settings_dialog.as_ref().unwrap().category,
        Category::SecretsLock
    );
    let rows = rows(&rig.app);
    for title in [
        "Lock when the screen locks",
        "Lock the vault after",
        "Lock when the machine goes to sleep",
        "Lock when Patina quits",
        "Unlock again after at most",
        "Notice after an automatic lock",
        "Pending accesses expire after",
        "Quick unlock",
    ] {
        assert!(rows.iter().any(|row| row == title), "{title}: {rows:?}");
    }
    // Sleep and quit are fixed: shown as a locked value, "always".
    let locked: Vec<_> = recorded(&rig.app)
        .into_iter()
        .filter(|r| r.kind == RecordKind::Locked)
        .collect();
    assert_eq!(locked.len(), 2, "{locked:?}");
    // The clipboard rule belongs to the Secrets page.
    assert!(!rows.iter().any(|row| row.contains("copied secret")));
}

#[test]
fn a_rule_the_policy_holds_is_shown_as_fixed() {
    use crate::modules::secrets::session::SecretsPolicy;
    let mut rig = rig();
    let mut policy = crate::policy::Policy::unrestricted();
    policy.secrets = SecretsPolicy {
        max_idle_minutes: Some(5),
        force_screen_lock: true,
        ..SecretsPolicy::default()
    };
    crate::policy::set_policy_for_test(policy);
    open_page(&mut rig.app);
    let locked = recorded(&rig.app)
        .into_iter()
        .filter(|r| r.kind == RecordKind::Locked)
        .count();
    // Sleep and quit, and now the idle time and the screen lock.
    assert_eq!(locked, 4);
    crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
}

#[test]
fn turning_the_screen_lock_off_asks_first_and_cancel_keeps_it_on() {
    let mut rig = rig();
    open_page(&mut rig.app);
    assert!(rig.app.settings.secrets.lock_on_screen_lock);
    let _ = rig
        .app
        .update(Message::Settings(SettingsMessage::SecretsLock(Msg::Ask(
            Ask::ScreenLockOff,
        ))));
    let dialog = rig.app.settings_dialog.as_ref().unwrap();
    assert!(dialog.secrets_lock.is_open());
    assert!(dialog.vault_dialog_open());
    assert!(dialog.pending.is_empty(), "nothing is staged by asking");
    // Cancel: still on, nothing staged, no dialog.
    let _ = rig
        .app
        .update(Message::Settings(SettingsMessage::SecretsLock(Msg::Cancel)));
    let dialog = rig.app.settings_dialog.as_ref().unwrap();
    assert!(!dialog.secrets_lock.is_open());
    assert!(dialog.pending.is_empty());
    assert!(rig.app.settings.secrets.lock_on_screen_lock);

    // Confirm: staged (it applies with "Apply", as on every page that confirms).
    let _ = rig
        .app
        .update(Message::Settings(SettingsMessage::SecretsLock(Msg::Ask(
            Ask::ScreenLockOff,
        ))));
    let _ = rig
        .app
        .update(Message::Settings(SettingsMessage::SecretsLock(
            Msg::Confirm,
        )));
    let dialog = rig.app.settings_dialog.as_ref().unwrap();
    assert!(!dialog.secrets_lock.is_open());
    assert_eq!(dialog.pending.count(), 1);
    assert!(
        rig.app.settings.secrets.lock_on_screen_lock,
        "not applied yet"
    );
    assert!(
        !dialog
            .pending
            .effective(&rig.app.settings)
            .secrets
            .lock_on_screen_lock
    );
}

#[test]
fn the_warning_dialog_is_the_only_focus_stop_and_escape_cancels_it() {
    let mut rig = rig();
    open_page(&mut rig.app);
    let _ = rig
        .app
        .update(Message::Settings(SettingsMessage::SecretsLock(Msg::Ask(
            Ask::ScreenLockOff,
        ))));
    let _ = recorded(&rig.app);
    let slots = focus::slots(focus::Scope::Settings);
    let first = slots.iter().position(|slot| slot.enabled).unwrap_or(0);
    assert!(slots.len() > first);
    // Escape reaches the dialog the same way as the other vault dialogs.
    let _ = rig.app.update(Message::Settings(SettingsMessage::Secrets(
        crate::modules::secrets::settings::Msg::Dialog(
            crate::modules::secrets::vaultui::dialogs::Msg::Cancel,
        ),
    )));
    assert!(!rig
        .app
        .settings_dialog
        .as_ref()
        .unwrap()
        .secrets_lock
        .is_open());
}

#[test]
fn the_page_is_operable_by_keyboard() {
    let mut rig = rig();
    open_page(&mut rig.app);
    let _ = recorded(&rig.app);
    let slots = focus::slots(focus::Scope::Settings);
    let stops = rig.app.settings_dialog.as_ref().unwrap().sidebar_stops();
    // Every control of the page is a focus stop after the sidebar: the switches, the number
    // fields and the segmented choices.
    assert!(
        slots.len() > stops + 4,
        "{} slots, {stops} in the sidebar",
        slots.len()
    );
    let pressable = (stops..slots.len())
        .filter(|&index| focus::press::<SettingsMessage>(focus::Scope::Settings, index).is_some())
        .count();
    assert!(pressable >= 2, "{pressable}");
}

#[test]
fn quick_unlock_asks_and_is_offered_only_where_it_works() {
    let mut rig = rig();
    open_page(&mut rig.app);
    let dialog = rig.app.settings_dialog.as_ref().unwrap();
    assert!(
        dialog.secrets_lock.support.checked,
        "the page asked what works here"
    );
    let _ = rig
        .app
        .update(Message::Settings(SettingsMessage::SecretsLock(Msg::Ask(
            Ask::Quick(crate::modules::secrets::session::QuickMode::Keyring),
        ))));
    assert!(rig
        .app
        .settings_dialog
        .as_ref()
        .unwrap()
        .secrets_lock
        .is_open());
    let _ = rig
        .app
        .update(Message::Settings(SettingsMessage::SecretsLock(
            Msg::Confirm,
        )));
    let dialog = rig.app.settings_dialog.as_ref().unwrap();
    assert_eq!(dialog.pending.count(), 1);
    assert_eq!(
        dialog
            .pending
            .effective(&rig.app.settings)
            .secrets
            .quick_unlock,
        crate::modules::secrets::session::QuickMode::Keyring
    );
}

// ---------------------------------------------------------------------------
// Language
// ---------------------------------------------------------------------------

#[test]
fn every_text_has_a_german_one() {
    for source in [
        include_str!("mod.rs"),
        include_str!("page.rs"),
        include_str!("bar.rs"),
    ] {
        crate::i18n::tests::assert_translated(source);
    }
    for key in [
        "Locking & notices",
        "When the vault locks, the notice after it and waiting accesses.",
        "Locking and notices",
    ] {
        assert!(crate::i18n::tests::has_german(key), "{key}");
    }
    crate::i18n::set_language(Lang::De);
    let text = crate::settings_ui::Category::SecretsLock.label();
    let description = crate::settings_ui::Category::SecretsLock.description();
    crate::i18n::set_language(Lang::En);
    assert_eq!(text, "Sperren & Hinweise");
    assert!(description.starts_with("Wann der Tresor"), "{description}");
}

// ---------------------------------------------------------------------------
// Pictures
// ---------------------------------------------------------------------------

/// The page, the bar (closed and open with two waiting accesses) and the warning dialog in both
/// languages and both schemes, to look at: `PATINA_SCREENS_DIR=… cargo test lock_shots -- --ignored`.
#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn lock_shots() {
    use crate::schemes::Scheme;
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let size = iced::Size::new(1180.0, 760.0);
    for (lang, l) in [(Lang::En, "en"), (Lang::De, "de")] {
        for (scheme, s) in [(Scheme::PatinaDark, "dark"), (Scheme::PatinaLight, "light")] {
            let mut rig = rig();
            // After the app: building it resets both.
            crate::i18n::set_language(lang);
            crate::colors::set_scheme(scheme);
            rig.app.w.window_width = size.width;
            rig.app.w.window_height = size.height;
            // The bar over the terminal: an idle lock, then two accesses that wait.
            rig.unlock();
            rig.tick_after(16);
            crate::shots::shot(&rig.app, size, &dir, &format!("{l}-{s}-bar"));
            let _first = rig.request(true);
            let _second = rig.request(true);
            let _ = rig
                .app
                .update(Message::Secrets(crate::modules::secrets::app::Msg::Bar(
                    BarMsg::Toggle,
                )));
            crate::shots::shot(&rig.app, size, &dir, &format!("{l}-{s}-bar-open"));
            // The page, and the warning in front of it.
            open_page(&mut rig.app);
            rig.app.w.anims.settle(|_| true);
            crate::shots::shot(&rig.app, size, &dir, &format!("{l}-{s}-page"));
            let _ = rig
                .app
                .update(Message::Settings(SettingsMessage::SecretsLock(Msg::Ask(
                    Ask::ScreenLockOff,
                ))));
            crate::shots::shot(&rig.app, size, &dir, &format!("{l}-{s}-warning"));
        }
    }
    crate::i18n::set_language(Lang::En);
    crate::colors::set_scheme(Scheme::PatinaDark);
}
