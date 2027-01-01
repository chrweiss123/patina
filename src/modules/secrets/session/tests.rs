// SPDX-License-Identifier: GPL-3.0-or-later
//! The lock state machine, quick unlock through it, and the factors. Everything runs on a
//! clock the test moves and on signals the test raises: no waiting, no bus, no hardware.

use std::sync::Arc;
use std::time::Duration;

use super::clock::FakeClock;
use super::factors::{self, Factors, Fido2Descriptor};
use super::ops::{self, CreateSpec, Done, FactorChoice, Op, OpError, Shared};
use super::quick::fake::MemoryHolder;
use super::signals::fake::FakeSignals;
use super::testing::{self, fake_key::FakeKey, PASSWORD};
use super::*;
use crate::modules::secrets::vault::{Fido2, NoFido, Password};
use crate::modules::secrets::vault2::{
    test_env, Credential as Cred, Error, FactorKind, FactorRef, LockInfo, LockType, NoFactors,
    OpenOptions,
};

struct Rig {
    secrets: Secrets,
    clock: FakeClock,
    signals: FakeSignals,
    dir: crate::test_dir::TempDir,
    rules: LockRules,
}

fn rig() -> Rig {
    let dir = crate::test_dir::TempDir::new();
    let clock = FakeClock::new();
    let signals = FakeSignals::default();
    let path = dir.path().join("vault");
    let secrets = Secrets::new(Some(path))
        .with_clock(Arc::new(clock.clone()))
        .with_signals(Box::new(signals.clone()));
    Rig {
        secrets,
        clock,
        signals,
        dir,
        rules: SecretSettings::default().effective(&SecretsPolicy::default()),
    }
}

impl Rig {
    fn unlock(&mut self) {
        let path = self.secrets.path().unwrap().to_owned();
        let vault = if path.exists() {
            testing::open(&path, PASSWORD)
        } else {
            testing::create(&path, PASSWORD)
        };
        self.secrets.begin_unlock();
        assert!(self.secrets.opened(vault));
    }

    fn quick(&mut self, mode: QuickMode) -> MemoryHolder {
        let holder = MemoryHolder::new(mode);
        let store = QuickStore::in_dir(Box::new(holder.clone()), self.dir.path());
        let secrets = std::mem::replace(&mut self.secrets, Secrets::new(None));
        self.secrets = secrets.with_quick(store);
        self.rules.quick = mode;
        holder
    }
}

#[test]
fn nothing_locks_before_the_idle_time_and_everything_after_it() {
    let mut rig = rig();
    rig.unlock();
    rig.clock.minutes(14);
    assert_eq!(rig.secrets.tick(&rig.rules), None);
    assert!(rig.secrets.is_unlocked());
    rig.clock.minutes(1);
    assert_eq!(rig.secrets.tick(&rig.rules), Some(LockReason::Idle));
    assert!(!rig.secrets.is_unlocked());
    assert_eq!(rig.secrets.state(), VaultState::Locked);
}

#[test]
fn use_restarts_the_idle_time_and_reading_does_not() {
    let mut rig = rig();
    rig.unlock();
    rig.clock.minutes(10);
    assert!(rig.secrets.vault().is_some());
    rig.clock.minutes(5);
    assert_eq!(rig.secrets.tick(&rig.rules), Some(LockReason::Idle));
    rig.unlock();
    rig.clock.minutes(10);
    rig.secrets.touch();
    rig.clock.minutes(10);
    assert_eq!(rig.secrets.tick(&rig.rules), None);
    rig.secrets.vault_mut();
    rig.clock.minutes(14);
    assert_eq!(rig.secrets.tick(&rig.rules), None);
}

#[test]
fn a_screen_lock_locks_at_once_when_the_rule_is_on_and_not_when_it_is_off() {
    let mut rig = rig();
    rig.unlock();
    rig.signals.screen_lock();
    assert_eq!(rig.secrets.tick(&rig.rules), Some(LockReason::ScreenLocked));
    rig.unlock();
    rig.rules.screen_lock = false;
    rig.signals.screen_lock();
    assert_eq!(rig.secrets.tick(&rig.rules), None);
    assert!(rig.secrets.is_unlocked());
}

#[test]
fn a_sleep_locks_even_with_the_screen_rule_off_and_the_machine_may_go_on() {
    let mut rig = rig();
    rig.unlock();
    rig.rules.screen_lock = false;
    rig.signals.sleep();
    assert_eq!(rig.secrets.tick(&rig.rules), Some(LockReason::Suspend));
    assert!(rig.signals.ready.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!rig.signals.armed.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn the_longest_time_unlocked_counts_from_the_password_and_wins_over_use() {
    let mut rig = rig();
    rig.rules.max_unlocked = Duration::from_secs(4 * 3600);
    rig.unlock();
    for _ in 0..15 {
        rig.clock.minutes(15);
        rig.secrets.touch();
        let _ = rig.secrets.tick(&rig.rules);
    }
    // 15 x 15 minutes is over 3 hours: still open; one more step passes the 4 hours.
    assert!(rig.secrets.is_unlocked());
    rig.clock.minutes(15);
    rig.secrets.touch();
    assert_eq!(rig.secrets.tick(&rig.rules), Some(LockReason::MaxAge));
}

#[test]
fn an_automatic_lock_leaves_a_notice_and_a_manual_one_does_not() {
    let mut rig = rig();
    rig.unlock();
    rig.clock.minutes(15);
    rig.secrets.tick(&rig.rules);
    let notice = rig.secrets.notice().expect("a notice");
    assert_eq!(notice.reason, LockReason::Idle);
    assert_eq!(notice.at, rig.clock.unix());
    rig.secrets.dismiss_notice();
    assert!(rig.secrets.notice().is_none());

    rig.unlock();
    assert!(rig.secrets.lock());
    assert!(rig.secrets.notice().is_none());

    // The notice rule off: an automatic lock leaves none either.
    rig.unlock();
    rig.rules.notice = false;
    rig.signals.screen_lock();
    rig.secrets.tick(&rig.rules);
    assert!(rig.secrets.notice().is_none());
}

#[test]
fn unlocking_again_clears_the_notice() {
    let mut rig = rig();
    rig.unlock();
    rig.clock.minutes(15);
    rig.secrets.tick(&rig.rules);
    assert!(rig.secrets.notice().is_some());
    rig.unlock();
    assert!(rig.secrets.notice().is_none());
}

#[test]
fn a_screen_lock_during_the_unlock_keeps_the_vault_locked() {
    let mut rig = rig();
    let path = rig.secrets.path().unwrap().to_owned();
    let vault = testing::create(&path, PASSWORD);
    rig.secrets.begin_unlock();
    rig.signals.screen_lock();
    assert!(!rig.secrets.opened(vault));
    assert!(!rig.secrets.is_unlocked());
}

#[test]
fn a_lock_while_the_vault_is_away_wipes_it_when_it_returns() {
    let mut rig = rig();
    rig.unlock();
    let vault = rig.secrets.start_job().expect("the vault");
    assert_eq!(rig.secrets.state(), VaultState::Busy);
    assert!(rig.secrets.start_job().is_none());
    assert!(rig.secrets.is_unlocked());
    rig.signals.sleep();
    assert_eq!(rig.secrets.tick(&rig.rules), Some(LockReason::Suspend));
    assert!(!rig.secrets.is_unlocked());
    assert!(!rig.secrets.finish_job(Some(vault)));
    assert!(rig.secrets.vault().is_none());
    assert_eq!(rig.secrets.state(), VaultState::Locked);
}

#[test]
fn a_job_that_comes_back_in_time_keeps_the_vault() {
    let mut rig = rig();
    rig.unlock();
    let vault = rig.secrets.start_job().unwrap();
    rig.clock.minutes(30);
    // Idle time does not lock a vault at work.
    assert_eq!(rig.secrets.tick(&rig.rules), None);
    assert!(rig.secrets.finish_job(Some(vault)));
    assert!(rig.secrets.vault().is_some());
}

#[test]
fn the_status_counts_the_minutes_left_by_the_nearer_limit() {
    let mut rig = rig();
    assert_eq!(
        rig.secrets.status(&rig.rules),
        LockStatus {
            unlocked: false,
            minutes_left: None,
            quick: None
        }
    );
    rig.unlock();
    assert_eq!(rig.secrets.status(&rig.rules).minutes_left, Some(15));
    rig.clock.advance(Duration::from_secs(14 * 60 + 1));
    assert_eq!(rig.secrets.status(&rig.rules).minutes_left, Some(1));
    rig.secrets.touch();
    rig.rules.max_unlocked = Duration::from_secs(14 * 60 + 1 + 5 * 60);
    assert_eq!(rig.secrets.status(&rig.rules).minutes_left, Some(5));
}

#[test]
fn quick_unlock_exists_only_after_the_idle_lock() {
    for how in 0..5 {
        let mut rig = rig();
        let _holder = rig.quick(QuickMode::Keyring);
        rig.unlock();
        match how {
            0 => {
                rig.clock.minutes(15);
                rig.secrets.tick(&rig.rules);
            }
            1 => {
                rig.signals.screen_lock();
                rig.secrets.tick(&rig.rules);
            }
            2 => {
                rig.signals.sleep();
                rig.secrets.tick(&rig.rules);
            }
            3 => {
                rig.secrets.lock();
            }
            _ => {
                rig.secrets.quit();
            }
        }
        assert_eq!(rig.secrets.quick_offer().is_some(), how == 0, "case {how}");
    }
}

#[test]
fn quick_unlock_opens_once_and_does_not_extend_the_longest_time() {
    let mut rig = rig();
    let holder = rig.quick(QuickMode::Keyring);
    rig.rules.max_unlocked = Duration::from_secs(60 * 60);
    rig.unlock();
    rig.clock.minutes(15);
    rig.secrets.tick(&rig.rules);
    let (mode, minutes) = rig.secrets.quick_offer().expect("an offer");
    assert_eq!((mode, minutes), (QuickMode::Keyring, 60));
    assert!(!holder.keys.lock().unwrap().is_empty());

    let job = rig.secrets.quick_job().unwrap();
    let (vault, full) = job.run(test_env()).expect("quick unlock");
    rig.secrets.begin_unlock();
    assert!(rig.secrets.opened_quick(vault, full));
    // Used up.
    assert!(rig.secrets.quick_offer().is_none());
    assert!(holder.keys.lock().unwrap().is_empty());

    // 15 minutes were gone at the first lock; the hour counts from the password.
    rig.clock.minutes(44);
    rig.secrets.touch();
    assert_eq!(rig.secrets.tick(&rig.rules), None);
    rig.clock.minutes(1);
    rig.secrets.touch();
    assert_eq!(rig.secrets.tick(&rig.rules), Some(LockReason::MaxAge));
    assert!(rig.secrets.quick_offer().is_none());
}

#[test]
fn quick_unlock_ends_with_its_expiry_a_screen_lock_and_a_rule_change() {
    // Expiry.
    let mut rig = rig();
    rig.quick(QuickMode::Keyring);
    rig.unlock();
    rig.clock.minutes(15);
    rig.secrets.tick(&rig.rules);
    rig.clock.minutes(61);
    assert!(rig.secrets.quick_offer().is_none());
    assert!(rig.secrets.quick_job().is_none());

    // A screen lock while only the quick key waits.
    let mut rig = self::rig();
    let holder = rig.quick(QuickMode::Keyring);
    rig.unlock();
    rig.clock.minutes(15);
    rig.secrets.tick(&rig.rules);
    assert!(rig.secrets.quick_offer().is_some());
    rig.signals.screen_lock();
    rig.secrets.tick(&rig.rules);
    assert!(rig.secrets.quick_offer().is_none());
    assert!(holder.keys.lock().unwrap().is_empty());

    // The rule turned off (or the policy forbids it).
    let mut rig = self::rig();
    let holder = rig.quick(QuickMode::Keyring);
    rig.unlock();
    rig.clock.minutes(15);
    rig.secrets.tick(&rig.rules);
    rig.rules.quick = QuickMode::Off;
    rig.secrets.tick(&rig.rules);
    assert!(rig.secrets.quick_offer().is_none());
    assert!(holder.keys.lock().unwrap().is_empty());
}

#[test]
fn quick_unlock_off_stores_nothing() {
    let mut rig = rig();
    let holder = rig.quick(QuickMode::Keyring);
    rig.rules.quick = QuickMode::Off;
    rig.unlock();
    rig.clock.minutes(15);
    rig.secrets.tick(&rig.rules);
    assert!(holder.keys.lock().unwrap().is_empty());
    assert!(rig.secrets.quick_offer().is_none());
}

#[test]
fn a_refusing_holder_leaves_a_locked_vault_and_nothing_stored() {
    let mut rig = rig();
    let holder = rig.quick(QuickMode::Tpm);
    rig.unlock();
    rig.clock.minutes(15);
    rig.secrets.tick(&rig.rules);
    *holder.refuse.lock().unwrap() = true;
    let job = rig.secrets.quick_job().unwrap();
    assert!(job.run(test_env()).is_err());
    assert!(holder.keys.lock().unwrap().is_empty());
    assert!(rig.secrets.quick_offer().is_none() || rig.secrets.quick_job().is_some());
}

#[test]
fn the_start_of_patina_removes_what_a_crash_left() {
    let dir = crate::test_dir::TempDir::new();
    let holder = MemoryHolder::new(QuickMode::Keyring);
    let store = QuickStore::in_dir(Box::new(holder.clone()), dir.path());
    let key = crate::modules::secrets::vault::LockedBytes::from_slice(&[9; 32]);
    store
        .store(
            &[1; 16],
            &key,
            BootTime::from_secs(1),
            BootTime::from_secs(9999),
        )
        .unwrap();
    assert!(!holder.keys.lock().unwrap().is_empty());
    let store = QuickStore::in_dir(Box::new(holder.clone()), dir.path());
    let _ = Secrets::new(None).with_quick(store);
    assert!(holder.keys.lock().unwrap().is_empty());
}

#[test]
fn the_state_follows_the_files() {
    let dir = crate::test_dir::TempDir::new();
    assert_eq!(Secrets::new(None).state(), VaultState::Unavailable);
    let path = dir.path().join("vault");
    let secrets = Secrets::new(Some(path.clone()));
    assert_eq!(secrets.state(), VaultState::NoVault);
    drop(testing::create(&path, PASSWORD));
    assert_eq!(secrets.state(), VaultState::Locked);
}

/// The bytes of a valid vault of 3.1 and of 3.0.
fn valid_files(dir: &Path) -> (Vec<u8>, Vec<u8>) {
    drop(testing::create(&dir.join("new"), PASSWORD));
    drop(crate::modules::secrets::vault::test_vault(&dir.join("old")));
    (
        std::fs::read(dir.join("new")).unwrap(),
        std::fs::read(dir.join("old")).unwrap(),
    )
}

/// What can be at a vault path besides a good file (`valid` is one).
fn put_at(kind: &str, path: &Path, valid: &[u8]) {
    use std::os::unix::fs::PermissionsExt;
    match kind {
        "garbage" => std::fs::write(path, b"not a vault at all").unwrap(),
        "empty" => std::fs::write(path, b"").unwrap(),
        "header" => std::fs::write(path, &valid[..12]).unwrap(),
        "truncated" => std::fs::write(path, &valid[..valid.len() - 20]).unwrap(),
        "damaged-header" => {
            let mut bytes = valid.to_vec();
            bytes[..8].fill(0x55);
            std::fs::write(path, bytes).unwrap();
        }
        "folder" => std::fs::create_dir(path).unwrap(),
        "dangling-link" => {
            std::os::unix::fs::symlink(path.with_extension("nowhere"), path).unwrap()
        }
        "unreadable" => {
            std::fs::write(path, valid).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o0)).unwrap();
        }
        other => panic!("{other}"),
    }
}

const BAD: [&str; 8] = [
    "garbage",
    "empty",
    "header",
    "truncated",
    "damaged-header",
    "folder",
    "dangling-link",
    "unreadable",
];

fn is_root() -> bool {
    // Root reads a file without rights: that case cannot be made.
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

#[test]
fn a_damaged_vault_of_3_1_is_unreadable_never_no_vault() {
    for kind in BAD {
        if kind == "unreadable" && is_root() {
            continue;
        }
        let dir = crate::test_dir::TempDir::new();
        let (valid, _) = valid_files(dir.path());
        let path = dir.path().join("vault2");
        put_at(kind, &path, &valid);
        let secrets = Secrets::new(Some(path.clone())).with_legacy(Some(dir.path().join("old")));
        assert_eq!(
            secrets.state(),
            VaultState::Unreadable(Which::Current),
            "{kind}: the vault of 3.0 next to it is not offered over it"
        );
        assert_eq!(
            secrets.unreadable_path(),
            Some((path.as_path(), Which::Current))
        );
        assert_eq!(secrets.legacy_info(), None, "{kind}");
    }
}

#[test]
fn a_damaged_vault_of_3_0_is_unreadable_and_a_good_one_is_offered() {
    for kind in BAD {
        if kind == "unreadable" && is_root() {
            continue;
        }
        let dir = crate::test_dir::TempDir::new();
        let (_, valid) = valid_files(dir.path());
        let old = dir.path().join("legacy");
        put_at(kind, &old, &valid);
        let secrets = Secrets::new(Some(dir.path().join("vault2"))).with_legacy(Some(old.clone()));
        assert_eq!(
            secrets.state(),
            VaultState::Unreadable(Which::Legacy),
            "{kind}"
        );
        assert_eq!(
            secrets.unreadable_path(),
            Some((old.as_path(), Which::Legacy))
        );
    }
    let dir = crate::test_dir::TempDir::new();
    let (_, valid) = valid_files(dir.path());
    let old = dir.path().join("old");
    let secrets = Secrets::new(Some(dir.path().join("vault2"))).with_legacy(Some(old));
    assert!(matches!(secrets.state(), VaultState::MigrationPending(_)));
    // No file of 3.0 at all is the ordinary "no vault"; so is no place for it.
    let secrets =
        Secrets::new(Some(dir.path().join("vault2"))).with_legacy(Some(dir.path().join("missing")));
    assert_eq!(secrets.state(), VaultState::NoVault);
    assert!(!valid.is_empty());
}

#[test]
fn the_verdict_follows_the_file_when_it_is_repaired_or_replaced() {
    let dir = crate::test_dir::TempDir::new();
    let (valid, old_valid) = valid_files(dir.path());
    let path = dir.path().join("vault2");
    let old = dir.path().join("legacy");
    let secrets = Secrets::new(Some(path.clone())).with_legacy(Some(old.clone()));
    assert_eq!(secrets.state(), VaultState::NoVault);
    std::fs::write(&old, &old_valid[..20]).unwrap();
    assert_eq!(secrets.state(), VaultState::Unreadable(Which::Legacy));
    std::fs::write(&old, &old_valid).unwrap();
    assert!(matches!(secrets.state(), VaultState::MigrationPending(_)));
    std::fs::write(&path, &valid[..20]).unwrap();
    assert_eq!(secrets.state(), VaultState::Unreadable(Which::Current));
    std::fs::write(&path, &valid).unwrap();
    assert_eq!(secrets.state(), VaultState::Locked);
    // The file goes bad under a running Patina: it is noticed at the next look.
    std::fs::write(&path, &valid[..valid.len() / 2]).unwrap();
    assert_eq!(secrets.state(), VaultState::Unreadable(Which::Current));
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(secrets.state(), VaultState::MigrationPending(_)));
}

#[test]
fn a_vault_that_parses_but_does_not_open_is_locked_not_unreadable() {
    // The structure is fine; only the unlock can tell more.
    let dir = crate::test_dir::TempDir::new();
    let (mut valid, _) = valid_files(dir.path());
    let path = dir.path().join("vault2");
    // The same file with a flipped byte in the sealed part: it parses, it does not open.
    let last = valid.len() - 1;
    valid[last] ^= 1;
    std::fs::write(&path, &valid).unwrap();
    assert_eq!(Secrets::new(Some(path)).state(), VaultState::Locked);
}

#[test]
fn the_policy_only_tightens_and_says_what_it_holds() {
    let own = SecretSettings {
        lock_after_minutes: 60,
        lock_on_screen_lock: false,
        max_unlocked_hours: 24,
        pending_minutes: 30,
        quick_unlock: QuickMode::Keyring,
        clipboard_clear_seconds: 0,
        ..SecretSettings::default()
    };
    let none = own.effective(&SecretsPolicy::default());
    assert_eq!(none.idle, Duration::from_secs(3600));
    assert!(!none.screen_lock && none.clipboard_clear.is_none());
    assert!(RuleId::ALL.iter().all(|id| !none.held(*id)));

    let policy = SecretsPolicy {
        max_idle_minutes: Some(10),
        max_unlocked_hours: Some(8),
        force_screen_lock: true,
        max_pending_minutes: Some(5),
        quick_unlock: Some(QuickCeiling::TpmOnly),
        max_clipboard_seconds: Some(20),
    };
    let tight = own.effective(&policy);
    assert_eq!(tight.idle, Duration::from_secs(600));
    assert_eq!(tight.max_unlocked, Duration::from_secs(8 * 3600));
    assert!(tight.screen_lock);
    assert_eq!(tight.pending, Duration::from_secs(300));
    assert_eq!(tight.quick, QuickMode::Off);
    assert_eq!(tight.clipboard_clear, Some(Duration::from_secs(20)));
    for id in [
        RuleId::Idle,
        RuleId::MaxAge,
        RuleId::ScreenLock,
        RuleId::PendingExpiry,
        RuleId::QuickUnlock,
        RuleId::ClipboardClear,
    ] {
        assert!(tight.held(id), "{id:?}");
    }
    // A user value stricter than the policy stays.
    let strict = SecretSettings {
        lock_after_minutes: 3,
        ..own
    }
    .effective(&policy);
    assert_eq!(strict.idle, Duration::from_secs(180));
}

// ---- factors ----------------------------------------------------------------------------

fn spec_with(factor: FactorChoice) -> CreateSpec {
    CreateSpec {
        factor,
        ..CreateSpec::standard(Password::new(PASSWORD.as_bytes()))
    }
}

fn open_with(
    path: &std::path::Path,
    fido: &dyn Fido2,
    key_file: Option<std::path::PathBuf>,
) -> Result<Vault, Error> {
    Vault::open(
        test_env(),
        path,
        Cred::Password {
            password: &Password::new(PASSWORD.as_bytes()),
            factors: &Factors { fido, key_file },
        },
        OpenOptions::default(),
    )
}

#[test]
fn a_vault_with_a_security_key_needs_the_password_and_the_key_and_a_touch() {
    let dir = crate::test_dir::TempDir::new();
    let path = dir.path().join("vault");
    let key = FakeKey::new(3);
    let (vault, _) = ops::create_with(
        test_env(),
        &path,
        spec_with(FactorChoice::SecurityKey { pin: None }),
        &key,
    )
    .unwrap();
    drop(vault);
    // Making the credential and asking for its secret: two touches.
    assert_eq!(key.touches.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(open_with(&path, &key, None).is_ok());
    // Not plugged in.
    key.plugged
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(open_with(&path, &key, None).is_err());
    key.plugged.store(true, std::sync::atomic::Ordering::SeqCst);
    // Not touched.
    key.touched
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(open_with(&path, &key, None).is_err());
    // Another key.
    assert!(open_with(&path, &FakeKey::new(4), None).is_err());
    // No key support at all, and the password alone.
    assert!(open_with(&path, &NoFido, None).is_err());
    let alone = Vault::open(
        test_env(),
        &path,
        Cred::Password {
            password: &Password::new(PASSWORD.as_bytes()),
            factors: &NoFactors,
        },
        OpenOptions::default(),
    );
    assert!(alone.is_err());
}

fn key_locks(locks: &[LockInfo]) -> usize {
    locks
        .iter()
        .filter(|lock| lock.kind == LockType::PasswordWithFactor(FactorKind::Fido2HmacSecret))
        .count()
}

#[test]
fn a_spare_key_has_its_own_lock() {
    let dir = crate::test_dir::TempDir::new();
    let path = dir.path().join("vault");
    let first = FakeKey::new(1);
    let second = FakeKey::new(2);
    let (mut vault, _) = ops::create_with(
        test_env(),
        &path,
        spec_with(FactorChoice::SecurityKey { pin: None }),
        &first,
    )
    .unwrap();
    assert_eq!(key_locks(&vault.status().locks), 1);
    let done = ops::run_with(
        &mut vault,
        Op::AddSecurityKey {
            pin: None,
            current: Some(Password::new(PASSWORD.as_bytes())),
            label: "spare".into(),
        },
        None,
        &Shared::default(),
        &second,
    )
    .unwrap();
    assert!(matches!(done, Done::LockAdded));
    assert_eq!(key_locks(&vault.status().locks), 2);
    drop(vault);
    assert!(open_with(&path, &first, None).is_ok());
    assert!(open_with(&path, &second, None).is_ok());
}

#[test]
fn a_new_vault_has_no_key_lock_only_the_recovery_lock() {
    let dir = crate::test_dir::TempDir::new();
    let vault = testing::create(&dir.path().join("vault"), PASSWORD);
    assert_eq!(key_locks(&vault.status().locks), 0);
    assert!(vault
        .status()
        .locks
        .iter()
        .any(|lock| lock.kind == LockType::Recovery));
}

#[test]
fn adding_the_first_factor_removes_the_plain_password_lock() {
    let dir = crate::test_dir::TempDir::new();
    let path = dir.path().join("vault");
    let mut vault = testing::create(&path, PASSWORD);
    let key = FakeKey::new(5);
    ops::run_with(
        &mut vault,
        Op::AddSecurityKey {
            pin: None,
            current: Some(Password::new(PASSWORD.as_bytes())),
            label: String::new(),
        },
        None,
        &Shared::default(),
        &key,
    )
    .unwrap();
    assert!(!vault
        .status()
        .locks
        .iter()
        .any(|l| l.kind == LockType::Password));
    drop(vault);
    assert!(open_with(&path, &NoFido, None).is_err());
    assert!(open_with(&path, &key, None).is_ok());

    // And back: no factors, one plain lock.
    let mut vault = open_with(&path, &key, None).unwrap();
    ops::run_with(
        &mut vault,
        Op::RemoveFactors {
            current: Some(Password::new(PASSWORD.as_bytes())),
            label: String::new(),
        },
        None,
        &Shared::default(),
        &key,
    )
    .unwrap();
    drop(vault);
    assert!(open_with(&path, &NoFido, None).is_ok());
}

#[test]
fn a_key_file_is_a_factor_and_its_path_is_nowhere_in_the_vault() {
    let dir = crate::test_dir::TempDir::new();
    let path = dir.path().join("vault");
    let file = dir.path().join("my-secret-key-file.bin");
    std::fs::write(&file, b"some bytes that are the key").unwrap();
    let other = dir.path().join("other.bin");
    std::fs::write(&other, b"some bytes that are not the key").unwrap();
    let (vault, _) = ops::create_with(
        test_env(),
        &path,
        spec_with(FactorChoice::KeyFile(file.clone())),
        &NoFido,
    )
    .unwrap();
    drop(vault);
    let bytes = std::fs::read(&path).unwrap();
    assert!(!bytes.windows(12).any(|w| w == b"my-secret-ke"));
    assert!(open_with(&path, &NoFido, Some(file.clone())).is_ok());
    assert!(open_with(&path, &NoFido, Some(other)).is_err());
    assert!(open_with(&path, &NoFido, None).is_err());
    assert!(open_with(&path, &NoFido, Some(dir.path().join("missing"))).is_err());
}

#[test]
fn a_key_file_gives_the_same_secret_for_the_same_file_and_salt_only() {
    use crate::modules::secrets::vault2::FactorSource;
    let dir = crate::test_dir::TempDir::new();
    let file = dir.path().join("k");
    std::fs::write(&file, b"abc").unwrap();
    let a = factors::enroll_key_file(&file).unwrap();
    let b = factors::enroll_key_file(&file).unwrap();
    // Fresh salt per lock: the descriptors and the secrets differ for the same file.
    assert_ne!(a.reference.descriptor, b.reference.descriptor);
    let source = Factors {
        fido: &NoFido,
        key_file: Some(file.clone()),
    };
    let again = source.secret(&a.reference).unwrap();
    let again2 = source.secret(&a.reference).unwrap();
    assert_eq!(again.0.as_slice(), again2.0.as_slice());
    assert_eq!(again.0.as_slice(), a.secret.0.as_slice());
    assert_ne!(again.0.as_slice(), b.secret.0.as_slice());
    // The descriptor is the version and the salt, nothing about the file.
    assert_eq!(a.reference.descriptor.len(), 33);
}

#[test]
fn bad_key_files_are_refused() {
    let dir = crate::test_dir::TempDir::new();
    let empty = dir.path().join("empty");
    std::fs::write(&empty, b"").unwrap();
    assert!(factors::enroll_key_file(&empty).is_err());
    assert!(factors::enroll_key_file(dir.path()).is_err());
    assert!(factors::enroll_key_file(&dir.path().join("none")).is_err());
    // A FIFO is no file: refused at once, not waited for.
    let fifo = dir.path().join("fifo");
    crate::config::make_fifo(&fifo);
    assert!(factors::enroll_key_file(&fifo).is_err());
}

#[test]
fn the_descriptor_round_trips_and_every_other_form_is_refused() {
    let key = FakeKey::new(8);
    let factor = factors::enroll_security_key(&key, None).unwrap();
    let bytes = factor.reference.descriptor.clone();
    let descriptor = Fido2Descriptor::decode(&bytes).expect("decodes");
    assert_eq!(descriptor.encode(), bytes);
    assert_eq!(descriptor.reference(), factor.reference);
    assert!(factors::credential_of(&factor.reference).is_some());
    assert!(factors::credential_of(&FactorRef {
        kind: FactorKind::KeyFile,
        descriptor: vec![1; 33]
    })
    .is_none());

    // Truncated at every length, extended, other version, empty id, compressed point.
    for len in 0..bytes.len() {
        assert!(Fido2Descriptor::decode(&bytes[..len]).is_none(), "{len}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(Fido2Descriptor::decode(&longer).is_none());
    let mut version = bytes.clone();
    version[0] = 2;
    assert!(Fido2Descriptor::decode(&version).is_none());
    let mut empty_id = bytes.clone();
    empty_id[1] = 0;
    empty_id[2] = 0;
    assert!(Fido2Descriptor::decode(&empty_id).is_none());
    let mut compressed = bytes.clone();
    compressed[3 + 64] = 0x02;
    assert!(Fido2Descriptor::decode(&compressed).is_none());
    // An id of 901 bytes.
    let mut huge = vec![1u8, 0x03, 0x85];
    huge.extend(std::iter::repeat_n(7, 901 + 65 + 32));
    huge[3 + 901] = 0x04;
    assert!(Fido2Descriptor::decode(&huge).is_none());
}

#[test]
fn the_translations_of_the_session_module_are_complete() {
    for source in [
        include_str!("mod.rs"),
        include_str!("settings.rs"),
        include_str!("factors.rs"),
        include_str!("ops.rs"),
        include_str!("quick/mod.rs"),
        include_str!("quick/tpm.rs"),
        include_str!("quick/keyring.rs"),
        include_str!("signals.rs"),
    ] {
        crate::i18n::tests::assert_translated(source);
    }
}

// ----- changes that need the password ----------------------------------------------------------

/// A vault as a quick unlock opens it: with its key, no password typed.
fn opened_by_key(path: &std::path::Path) -> Vault {
    let key = testing::open(path, PASSWORD).vault_key();
    Vault::open(
        test_env(),
        path,
        Cred::VaultKey(&key),
        OpenOptions::default(),
    )
    .unwrap()
}

#[test]
fn what_changes_who_can_open_the_vault_asks_for_the_password_also_after_a_quick_unlock() {
    let dir = crate::test_dir::TempDir::new();
    let path = dir.path().join("vault");
    drop(testing::create(&path, PASSWORD));
    let password = |text: &str| Some(Password::new(text.as_bytes()));
    let ops_of = |current: Option<Password>| {
        [
            Op::NewRecoveryCode {
                current: current.clone(),
            },
            Op::RemoveFactors {
                current: current.clone(),
                label: String::new(),
            },
            Op::AddKeyFile {
                path: std::path::PathBuf::from("/nonexistent"),
                current: current.clone(),
                label: String::new(),
            },
            Op::ChangePassword {
                current: current.clone(),
                new: Password::new(b"a different password"),
                params: None,
                allow_weaker: false,
                drop_unavailable: false,
            },
            Op::Rekey {
                current,
                password: Password::new(b"a different password"),
                cipher: None,
                allow_weaker: false,
                drop_unavailable: false,
            },
        ]
    };
    for opened in [testing::open(&path, PASSWORD), opened_by_key(&path)] {
        let mut vault = opened;
        for (current, error) in [
            (None, Error::PasswordNeeded),
            (password("not the password"), Error::Unlock),
        ] {
            for op in ops_of(current) {
                let err = ops::run_with(&mut vault, op, None, &Shared::default(), &NoFido);
                assert_eq!(err.err(), Some(OpError::Vault(error.clone())));
            }
        }
    }
    // Nothing was changed by the refusals: the old password still opens it.
    drop(testing::open(&path, PASSWORD));
    // The right password also opens the password session of a quick-unlocked vault.
    let mut vault = opened_by_key(&path);
    let done = ops::run_with(
        &mut vault,
        Op::NewRecoveryCode {
            current: password(PASSWORD),
        },
        None,
        &Shared::default(),
        &NoFido,
    );
    assert!(matches!(
        done,
        Ok(Done::Renewed(ops::Changed::RecoveryCode, Ok(_)))
    ));
}

#[test]
fn a_quick_unlock_ended_while_it_was_being_stored_leaves_nothing() {
    use std::sync::atomic::AtomicU64;
    let mut rig = rig();
    let holder = rig.quick(QuickMode::Keyring);
    rig.unlock();
    let store = rig.secrets.store_for(QuickMode::Keyring).unwrap().clone();
    let vault = rig.secrets.vault().unwrap();
    let (id, key) = (vault.vault_id(), vault.vault_key());
    let now = rig.secrets.clock().boot();
    let expires = now.plus(Duration::from_secs(600));
    // A manual lock or a screen lock came meanwhile (the count moved): what was made goes.
    let gen = AtomicU64::new(5);
    assert!(!store_quick_job(&store, &gen, 4, &id, &key, now, expires));
    assert!(store.expires(&id).is_none());
    assert!(holder.keys.lock().unwrap().is_empty());
    // Nothing came meanwhile: it stays.
    assert!(store_quick_job(&store, &gen, 5, &id, &key, now, expires));
    assert!(store.expires(&id).is_some());
    assert_eq!(holder.keys.lock().unwrap().len(), 1);
}

// ----- a change of who can open the vault gives it a new key ---------------------------------

/// A vault with the test password and its recovery code.
fn created_with_code(
    path: &std::path::Path,
) -> (Vault, crate::modules::secrets::vault2::RecoveryCode) {
    Vault::create(
        test_env(),
        path,
        &Password::new(PASSWORD.as_bytes()),
        crate::modules::secrets::vault2::Cipher::XChaCha20Poly1305,
        testing::SMALL,
        None,
        "",
    )
    .unwrap()
}

/// Whether the key that `copy` (a file of the vault from before) gives to `credential` still
/// opens the vault at `path`.
fn old_key_opens(copy: &std::path::Path, credential: Cred<'_>, path: &std::path::Path) -> bool {
    let old = Vault::open(
        test_env(),
        copy,
        credential,
        OpenOptions { accept_older: true },
    )
    .expect("the copy opens with what opened it before");
    let key = old.vault_key();
    Vault::open(
        test_env(),
        path,
        Cred::VaultKey(&key),
        OpenOptions::default(),
    )
    .is_ok()
}

fn prev_copies(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".prev"))
        .collect()
}

fn pw_op() -> Option<Password> {
    Some(Password::new(PASSWORD.as_bytes()))
}

#[test]
fn every_change_of_who_can_open_the_vault_leaves_a_copy_from_before_a_key_that_no_longer_opens_it()
{
    use crate::modules::secrets::vault2::RecoveryCode;
    let dir = crate::test_dir::TempDir::new();
    let path = dir.path().join("vault");
    let copy = dir.path().join("copy-from-before");
    let key_file = dir.path().join("key-file.bin");
    std::fs::write(&key_file, b"the bytes of a key file").unwrap();
    let new_password = Password::new(b"a different password");
    let run =
        |vault: &mut Vault, op: Op, key_file: Option<std::path::PathBuf>, fido: &dyn Fido2| {
            ops::run_with(vault, op, key_file, &Shared::default(), fido).unwrap()
        };
    let renewed = |done: Done, changed: ops::Changed| -> Option<RecoveryCode> {
        match done {
            Done::Renewed(got, Ok(report)) if got == changed => report.recovery_code,
            other => panic!("{changed:?}: {other:?}"),
        }
    };
    // A new password: the old password opens the copy, its key not the vault.
    let (mut vault, code) = created_with_code(&path);
    std::fs::copy(&path, &copy).unwrap();
    let done = run(
        &mut vault,
        Op::ChangePassword {
            current: pw_op(),
            new: new_password.clone(),
            params: None,
            allow_weaker: false,
            drop_unavailable: false,
        },
        None,
        &NoFido,
    );
    let fresh = renewed(done, ops::Changed::Password).expect("a new recovery code");
    drop(vault);
    let old_password = Password::new(PASSWORD.as_bytes());
    let by_password = Cred::Password {
        password: &old_password,
        factors: &NoFactors,
    };
    assert!(!old_key_opens(&copy, by_password, &path));
    assert!(!old_key_opens(&copy, Cred::Recovery(&code), &path));
    assert!(Vault::open(
        test_env(),
        &path,
        Cred::Recovery(&fresh),
        OpenOptions::default()
    )
    .is_ok());
    assert!(prev_copies(dir.path()).is_empty());

    // A new recovery code: the old code opens the copy, its key not the vault.
    let mut vault = Vault::open(
        test_env(),
        &path,
        Cred::Password {
            password: &new_password,
            factors: &NoFactors,
        },
        OpenOptions::default(),
    )
    .unwrap();
    std::fs::copy(&path, &copy).unwrap();
    let done = run(
        &mut vault,
        Op::NewRecoveryCode {
            current: Some(new_password.clone()),
        },
        None,
        &NoFido,
    );
    let newest = renewed(done, ops::Changed::RecoveryCode).expect("the new code");
    drop(vault);
    assert!(!old_key_opens(&copy, Cred::Recovery(&fresh), &path));
    assert!(Vault::open(
        test_env(),
        &path,
        Cred::Recovery(&newest),
        OpenOptions::default()
    )
    .is_ok());
    assert!(prev_copies(dir.path()).is_empty());

    // The first security key, the first key file: the password alone opens the copy, its
    // key not the vault.
    for first_key_file in [false, true] {
        std::fs::remove_file(&path).unwrap();
        let (mut vault, _) = created_with_code(&path);
        std::fs::copy(&path, &copy).unwrap();
        let key = FakeKey::new(6);
        let (op, file) = if first_key_file {
            let op = Op::AddKeyFile {
                path: key_file.clone(),
                current: pw_op(),
                label: String::new(),
            };
            (op, Some(key_file.clone()))
        } else {
            let op = Op::AddSecurityKey {
                pin: None,
                current: pw_op(),
                label: String::new(),
            };
            (op, None)
        };
        let done = run(&mut vault, op, file.clone(), &key);
        assert!(renewed(done, ops::Changed::FirstFactor).is_some());
        drop(vault);
        let by_password = Cred::Password {
            password: &old_password,
            factors: &NoFactors,
        };
        assert!(
            !old_key_opens(&copy, by_password, &path),
            "{first_key_file}"
        );
        assert!(open_with(&path, &key, file).is_ok());
        assert!(open_with(&path, &NoFido, None).is_err());
        assert!(prev_copies(dir.path()).is_empty());
    }

    // A lost key removed: found again, it opens the copy, its key not the vault.
    std::fs::remove_file(&path).unwrap();
    let lost = FakeKey::new(7);
    let kept = FakeKey::new(8);
    let (mut vault, _) = ops::create_with(
        test_env(),
        &path,
        spec_with(FactorChoice::SecurityKey { pin: None }),
        &lost,
    )
    .unwrap();
    let spare = Op::AddSecurityKey {
        pin: None,
        current: pw_op(),
        label: "kept".into(),
    };
    assert!(matches!(
        run(&mut vault, spare, None, &kept),
        Done::LockAdded
    ));
    std::fs::copy(&path, &copy).unwrap();
    let lost_lock = vault
        .status()
        .locks
        .iter()
        .find(|lock| lock.label != "kept" && lock.kind != LockType::Recovery)
        .unwrap()
        .id;
    let done = run(
        &mut vault,
        Op::RemoveLock {
            id: lost_lock,
            current: pw_op(),
        },
        None,
        &kept,
    );
    assert!(renewed(done, ops::Changed::LockRemoved).is_some());
    drop(vault);
    let lost_factors = Factors {
        fido: &lost,
        key_file: None,
    };
    let by_lost_key = Cred::Password {
        password: &old_password,
        factors: &lost_factors,
    };
    assert!(!old_key_opens(&copy, by_lost_key, &path));
    assert!(open_with(&path, &lost, None).is_err());
    assert!(open_with(&path, &kept, None).is_ok());
    assert!(prev_copies(dir.path()).is_empty());
}

#[test]
fn a_removed_lock_is_saved_and_told_when_the_other_key_is_not_at_hand_for_the_new_vault_key() {
    let dir = crate::test_dir::TempDir::new();
    let path = dir.path().join("vault");
    let lost = FakeKey::new(7);
    let kept = FakeKey::new(8);
    let (mut vault, _) = ops::create_with(
        test_env(),
        &path,
        spec_with(FactorChoice::SecurityKey { pin: None }),
        &lost,
    )
    .unwrap();
    let spare = Op::AddSecurityKey {
        pin: None,
        current: pw_op(),
        label: "kept".into(),
    };
    ops::run_with(&mut vault, spare, None, &Shared::default(), &kept).unwrap();
    let lost_lock = vault
        .status()
        .locks
        .iter()
        .find(|lock| lock.label != "kept" && lock.kind != LockType::Recovery)
        .unwrap()
        .id;
    let done = ops::run_with(
        &mut vault,
        Op::RemoveLock {
            id: lost_lock,
            current: pw_op(),
        },
        None,
        &Shared::default(),
        &NoFido,
    )
    .unwrap();
    assert!(
        matches!(
            done,
            Done::Renewed(
                ops::Changed::LockRemoved,
                Err(OpError::Vault(Error::FactorsUnavailable(_)))
            )
        ),
        "{done:?}"
    );
    drop(vault);
    // The removal is written: the lost key no longer opens the vault.
    assert!(open_with(&path, &lost, None).is_err());
    assert!(open_with(&path, &kept, None).is_ok());
}

#[test]
fn a_vault_the_recovery_code_opened_asks_for_its_password_before_a_key_is_added() {
    let dir = crate::test_dir::TempDir::new();
    let path = dir.path().join("vault");
    let (vault, code) = created_with_code(&path);
    drop(vault);
    let key = FakeKey::new(9);
    let mut vault = Vault::open(
        test_env(),
        &path,
        Cred::Recovery(&code),
        OpenOptions::default(),
    )
    .unwrap();
    for (current, error) in [
        (None, Error::PasswordNeeded),
        (Some(Password::new(b"not the password")), Error::Unlock),
    ] {
        let op = Op::AddSecurityKey {
            pin: None,
            current,
            label: String::new(),
        };
        let err = ops::run_with(&mut vault, op, None, &Shared::default(), &key);
        assert_eq!(err.err(), Some(OpError::Vault(error)));
    }
    let op = Op::AddSecurityKey {
        pin: None,
        current: pw_op(),
        label: String::new(),
    };
    let done = ops::run_with(&mut vault, op, None, &Shared::default(), &key).unwrap();
    assert!(matches!(
        done,
        Done::Renewed(ops::Changed::FirstFactor, Ok(_))
    ));
    drop(vault);
    assert!(open_with(&path, &key, None).is_ok());
}

#[test]
fn a_new_recovery_code_of_a_vault_with_a_key_file_needs_the_file_and_writes_nothing_without_it() {
    let dir = crate::test_dir::TempDir::new();
    let path = dir.path().join("vault");
    let file = dir.path().join("key-file.bin");
    std::fs::write(&file, b"the bytes of a key file").unwrap();
    let (mut vault, code) = ops::create_with(
        test_env(),
        &path,
        spec_with(FactorChoice::KeyFile(file.clone())),
        &NoFido,
    )
    .unwrap();
    let code = code.expect("a recovery code");
    let before = std::fs::read(&path).unwrap();
    let op = || Op::NewRecoveryCode { current: pw_op() };
    let err = ops::run_with(&mut vault, op(), None, &Shared::default(), &NoFido);
    assert!(matches!(
        err,
        Err(OpError::Vault(Error::FactorsUnavailable(_)))
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before, "nothing is written");
    let done = ops::run_with(
        &mut vault,
        op(),
        Some(file.clone()),
        &Shared::default(),
        &NoFido,
    )
    .unwrap();
    assert!(matches!(
        done,
        Done::Renewed(ops::Changed::RecoveryCode, Ok(_))
    ));
    drop(vault);
    assert!(Vault::open(
        test_env(),
        &path,
        Cred::Recovery(&code),
        OpenOptions::default()
    )
    .is_err());
    assert!(open_with(&path, &NoFido, Some(file)).is_ok());
}
