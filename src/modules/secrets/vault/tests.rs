// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the vault as a whole (small Argon2 parameters, temporary folders, fake security
//! keys; never the real data folder, never a real key).

use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use super::fido::tests::{FakeTools, SoftKey, CHALLENGE, ONE_KEY};
use super::kdf::tests::TEST_POLICY;
use super::lock::tests::FakeScreen;
use super::*;
use crate::test_dir::TempDir;

fn pw(text: &str) -> Password {
    Password::new(text.as_bytes())
}

fn name(text: &str) -> SecretName {
    SecretName::new(text).unwrap()
}

fn entry(value: &str) -> NewEntry {
    NewEntry {
        value: SecretValue::new(value.as_bytes()),
        user: Some("admin".into()),
        note: "rotate yearly".into(),
        approval: Approval::Confirm,
        used_in: vec!["db.example.com".into()],
    }
}

/// A security key in software: `hmac-secret` is HMAC-SHA-256 under its own secret; it counts
/// touches and can refuse them.
struct FakeKey {
    secret: [u8; 32],
    credential: Credential,
    touches: AtomicUsize,
    refuse: AtomicBool,
}

impl FakeKey {
    fn new(byte: u8) -> FakeKey {
        let mut public = [byte; 65];
        public[0] = 4;
        FakeKey {
            secret: [byte; 32],
            credential: Credential {
                id: vec![byte; 40],
                public,
            },
            touches: AtomicUsize::new(0),
            refuse: AtomicBool::new(false),
        }
    }

    fn touched(&self) -> Result<(), FidoError> {
        if self.refuse.load(Ordering::Relaxed) {
            return Err(FidoError::NotConfirmed);
        }
        self.touches.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

impl Fido2 for FakeKey {
    fn make_credential(&self, _pin: Option<&Password>) -> Result<Credential, FidoError> {
        self.touched()?;
        Ok(self.credential.clone())
    }

    fn hmac_secret(
        &self,
        credential: &Credential,
        salt: &[u8; 32],
    ) -> Result<memory::LockedBytes, FidoError> {
        self.touched()?;
        if *credential != self.credential {
            return Err(FidoError::NotConfirmed);
        }
        let key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, &self.secret);
        let tag = aws_lc_rs::hmac::sign(&key, salt);
        Ok(memory::LockedBytes::from_slice(tag.as_ref()))
    }

    fn touch(&self, credential: &Credential) -> Result<(), FidoError> {
        self.touched()?;
        if *credential != self.credential {
            return Err(FidoError::NotConfirmed);
        }
        Ok(())
    }
}

fn create(dir: &TempDir, password: &str) -> Vault {
    Vault::create_with(
        &dir.0.join("vault"),
        &pw(password),
        SecondFactor::None,
        &TEST_POLICY,
    )
    .unwrap()
}

fn unlock(dir: &TempDir, password: &str, fido: &dyn Fido2) -> Result<Vault, Error> {
    Vault::unlock_with(&dir.0.join("vault"), &pw(password), fido, &TEST_POLICY)
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_vault_round_trips_through_its_file() {
    let dir = TempDir::missing("secrets");
    let mut vault = create(&dir, "correct horse battery");
    assert!(vault.is_empty() && !vault.has_security_key());
    vault.put(name("db-prod"), entry("s3cr3t-db")).unwrap();
    vault.put(name("api.token"), entry("tok-123")).unwrap();
    let mut other = entry("other");
    other.user = None;
    other.approval = Approval::Blocked;
    other.used_in = vec![];
    vault.put(name("Z_last"), other).unwrap();
    // Folder 700, file 600, nothing else in the folder but the writers' (empty) lock file.
    let path = dir.0.join("vault");
    assert_eq!(mode(&dir.0), 0o700);
    assert_eq!(mode(&path), 0o600);
    let lock = dir.0.join("vault.lock");
    assert_eq!(mode(&lock), 0o600);
    assert_eq!(std::fs::metadata(&lock).unwrap().len(), 0);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2);
    // No value, name or note in the file in clear text.
    let raw = std::fs::read(&path).unwrap();
    for needle in ["s3cr3t-db", "tok-123", "db-prod", "rotate yearly", "admin"] {
        assert!(
            !raw.windows(needle.len()).any(|w| w == needle.as_bytes()),
            "{needle}"
        );
    }
    assert!(raw.starts_with(format::MAGIC));
    drop(vault);

    let vault = unlock(&dir, "correct horse battery", &NoFido).unwrap();
    let names: Vec<&str> = vault.names().map(SecretName::as_str).collect();
    assert_eq!(names, ["Z_last", "api.token", "db-prod"]);
    let approvals: Vec<Approval> = vault.entries().map(|(_, e)| e.approval()).collect();
    assert_eq!(
        approvals,
        [Approval::Blocked, Approval::Confirm, Approval::Confirm]
    );
    // Without a security key there is nothing to touch.
    assert_eq!(
        vault.touch(&NoFido).err(),
        Some(Error::Fido(FidoError::NotSetUp))
    );
    let db = vault.get(&name("db-prod")).unwrap();
    assert_eq!(db.value().as_str(), Some("s3cr3t-db"));
    assert_eq!(db.user(), Some("admin"));
    assert_eq!(db.note(), "rotate yearly");
    assert_eq!(db.approval(), Approval::Confirm);
    assert_eq!(db.used_in(), ["db.example.com"]);
    assert!(db.created() > 1_700_000_000 && db.changed() >= db.created());
    let last = vault.get(&name("Z_last")).unwrap();
    assert_eq!((last.user(), last.approval()), (None, Approval::Blocked));
    assert!(vault.get(&name("missing")).is_none());
    // Nothing printable shows a value.
    let shown = format!("{vault:?} {db:?}");
    assert!(!shown.contains("s3cr3t"), "{shown}");
}

#[test]
fn a_wrong_password_and_a_changed_file_are_the_same_error() {
    let dir = TempDir::missing("secrets");
    let mut vault = create(&dir, "correct horse battery");
    vault.put(name("a"), entry("v")).unwrap();
    drop(vault);
    assert_eq!(
        unlock(&dir, "correct horse batterY", &NoFido).err(),
        Some(Error::Unlock)
    );
    assert_eq!(unlock(&dir, "", &NoFido).err(), Some(Error::Unlock));
    let path = dir.0.join("vault");
    let good = std::fs::read(&path).unwrap();
    // Every single byte of the file changed: never opens; after the magic line always the
    // error of a wrong password.
    for at in 0..good.len() {
        let mut bad = good.clone();
        bad[at] ^= 0x01;
        std::fs::write(&path, &bad).unwrap();
        let err = unlock(&dir, "correct horse battery", &NoFido).err();
        let kdf = format::MAGIC.len() + 1..format::MAGIC.len() + 13;
        if at < format::MAGIC.len() {
            assert!(matches!(err, Some(Error::Format | Error::Unlock)), "{at}");
        } else if kdf.contains(&at) {
            // A bit in the key derivation's numbers may lift them over the ceiling.
            assert!(
                matches!(err, Some(Error::Unlock | Error::KdfLimit)),
                "byte {at}"
            );
        } else {
            assert_eq!(err, Some(Error::Unlock), "byte {at}");
        }
    }
    // Cut off, extended, oversized, empty, missing, a link, a folder.
    for bad in [&good[..good.len() - 1], &good[..100], &[][..]] {
        std::fs::write(&path, bad).unwrap();
        assert_eq!(
            unlock(&dir, "correct horse battery", &NoFido).err(),
            Some(Error::Unlock)
        );
    }
    let mut longer = good.clone();
    longer.extend_from_slice(b"appended");
    std::fs::write(&path, &longer).unwrap();
    assert_eq!(
        unlock(&dir, "correct horse battery", &NoFido).err(),
        Some(Error::Unlock)
    );
    std::fs::write(&path, vec![0u8; format::MAX_FILE + 1]).unwrap();
    assert_eq!(
        unlock(&dir, "correct horse battery", &NoFido).err(),
        Some(Error::TooLarge)
    );
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        unlock(&dir, "correct horse battery", &NoFido).err(),
        Some(Error::NoVault)
    );
    let target = dir.0.join("elsewhere");
    std::fs::write(&target, &good).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert_eq!(
        unlock(&dir, "correct horse battery", &NoFido).err(),
        Some(Error::Format)
    );
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(unlock(&dir, "correct horse battery", &NoFido).is_err());
    // The good file still opens.
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, &good).unwrap();
    assert_eq!(
        unlock(&dir, "correct horse battery", &NoFido)
            .unwrap()
            .len(),
        1
    );
}

/// Attack: a vault file whose header asks Argon2 for gigabytes or minutes of work. It is refused
/// with its own message, in both languages, before any key derivation (the test would run for
/// minutes, or be killed for its memory, if one started), and the file is left as it is.
#[test]
fn a_header_that_asks_for_too_much_key_derivation_is_refused_before_any_work() {
    let dir = TempDir::missing("secrets");
    drop(create(&dir, "correct horse battery"));
    let path = dir.0.join("vault");
    let good = std::fs::read(&path).unwrap();
    let at = format::MAGIC.len() + 1;
    for (m_kib, t, p) in [
        (u32::MAX, 3, 4),
        (4 * 1024 * 1024, 3, 4),
        (2 * 1024 * 1024, 16, 16),
        (1024 * 1024 + 1, 3, 4),
        (512 * 1024, 7, 4),
        (512 * 1024, 3, 9),
        (u32::MAX, u32::MAX, u32::MAX),
    ] {
        let mut bad = good.clone();
        bad[at..at + 4].copy_from_slice(&m_kib.to_be_bytes());
        bad[at + 4..at + 8].copy_from_slice(&t.to_be_bytes());
        bad[at + 8..at + 12].copy_from_slice(&p.to_be_bytes());
        std::fs::write(&path, &bad).unwrap();
        // The real policy: the test's own would be as small as the test vault's parameters.
        let started = std::time::Instant::now();
        let err = Vault::unlock(&path, &pw("correct horse battery"), &NoFido).err();
        assert_eq!(err, Some(Error::KdfLimit), "{m_kib} {t} {p}");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(
            std::fs::read(&path).unwrap(),
            bad,
            "the file is not touched"
        );
    }
    for lang in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
        crate::i18n::set_language(lang);
        let text = Error::KdfLimit.to_string();
        assert!(text.contains("key derivation") || text.contains("Schlüsselableitung"));
        assert_ne!(text, Error::Unlock.to_string());
    }
    crate::i18n::set_language(crate::i18n::Lang::En);
}

#[test]
fn every_write_has_a_fresh_nonce() {
    let dir = TempDir::missing("secrets");
    let mut vault = create(&dir, "correct horse battery");
    let path = dir.0.join("vault");
    let mut nonces = std::collections::HashSet::new();
    let nonce = || {
        let file = std::fs::read(&path).unwrap();
        format::nonce_of(&format::parse(&file, &TEST_POLICY).unwrap())
    };
    assert!(nonces.insert(nonce()));
    for round in 0..20 {
        // The same content again too: still a new nonce.
        vault.put(name("same"), entry("same value")).unwrap();
        assert!(nonces.insert(nonce()), "round {round}");
    }
}

#[test]
fn creating_refuses_short_passwords_and_existing_files() {
    let dir = TempDir::missing("secrets");
    let path = dir.0.join("vault");
    let short = Vault::create_with(&path, &pw("1234567"), SecondFactor::None, &TEST_POLICY);
    assert_eq!(short.err(), Some(Error::PasswordTooShort));
    // Characters, not bytes: eight umlauts are eight characters.
    assert!(Vault::create_with(&path, &pw("ääääääää"), SecondFactor::None, &TEST_POLICY).is_ok());
    let again = Vault::create_with(
        &path,
        &pw("another password"),
        SecondFactor::None,
        &TEST_POLICY,
    );
    assert_eq!(again.err(), Some(Error::Exists));
}

#[test]
fn new_vaults_use_the_target_parameters_and_weaker_ones_are_upgraded_on_unlock() {
    let dir = TempDir::missing("secrets");
    let path = dir.0.join("vault");
    // Made by an "older Patina" whose target was the floor.
    let old = Policy {
        floor: TEST_POLICY.floor,
        target: TEST_POLICY.floor,
    };
    let mut vault = Vault::create_with(
        &path,
        &pw("correct horse battery"),
        SecondFactor::None,
        &old,
    )
    .unwrap();
    vault.put(name("kept"), entry("still here")).unwrap();
    assert_eq!(vault.kdf_params(), TEST_POLICY.floor);
    drop(vault);
    let before = std::fs::read(&path).unwrap();
    let vault = unlock(&dir, "correct horse battery", &NoFido).unwrap();
    assert_eq!(vault.kdf_params(), TEST_POLICY.target);
    let after = std::fs::read(&path).unwrap();
    assert_ne!(before, after);
    let parsed = format::parse(&after, &TEST_POLICY).unwrap();
    assert_eq!(parsed.header.kdf, TEST_POLICY.target);
    let old_parsed = format::parse(&before, &TEST_POLICY).unwrap();
    assert_ne!(parsed.header.salt, old_parsed.header.salt);
    drop(vault);
    // Opens with the new parameters, values intact; no second upgrade.
    let vault = unlock(&dir, "correct horse battery", &NoFido).unwrap();
    assert_eq!(
        vault.get(&name("kept")).unwrap().value().as_str(),
        Some("still here")
    );
    assert_eq!(std::fs::read(&path).unwrap(), after);
    // Below the floor of a newer policy: refused like a wrong password.
    let stricter = Policy {
        floor: TEST_POLICY.target,
        target: TEST_POLICY.target,
    };
    std::fs::write(&path, &before).unwrap();
    assert_eq!(
        Vault::unlock_with(&path, &pw("correct horse battery"), &NoFido, &stricter).err(),
        Some(Error::Unlock)
    );
}

#[test]
fn locking_wipes_the_key_and_every_value() {
    let dir = TempDir::missing("secrets");
    let before = memory::live_buffers();
    let mut secrets = Secrets::new(Some(dir.0.join("vault")));
    let mut vault = create(&dir, "correct horse battery");
    for i in 0..5 {
        vault.put(name(&format!("n{i}")), entry("value")).unwrap();
    }
    secrets.opened(vault);
    assert!(secrets.is_unlocked() && secrets.exists());
    assert!(memory::live_buffers() > before);
    assert!(secrets.lock());
    assert!(!secrets.is_unlocked() && secrets.vault().is_none());
    // Every locked buffer (the key, each value, the plaintext) was dropped, which wipes it.
    assert_eq!(memory::live_buffers(), before);
    assert!(!secrets.lock());
}

#[test]
fn the_vault_locks_after_the_idle_time_and_on_a_screen_lock() {
    let dir = TempDir::missing("secrets");
    let screen = FakeScreen::default();
    let mut secrets = Secrets::new(Some(dir.0.join("vault"))).with_screen(Box::new(screen.clone()));
    // A screen lock from before the unlock does not count.
    screen.0.store(true, Ordering::Release);
    secrets.opened(create(&dir, "correct horse battery"));
    let idle = Duration::from_secs(600);
    let start = secrets.last_use;
    assert_eq!(secrets.tick_at(start, idle), None);
    assert!(secrets.is_unlocked());
    let later = BootTime::now();
    assert_eq!(
        secrets.tick_at(later, Duration::ZERO),
        Some(LockReason::Idle)
    );
    assert!(!secrets.is_unlocked());
    // Locked: nothing more to do.
    assert_eq!(secrets.tick_at(later, Duration::ZERO), None);

    secrets.opened(unlock(&dir, "correct horse battery", &NoFido).unwrap());
    screen.0.store(true, Ordering::Release);
    assert_eq!(
        secrets.tick_at(secrets.last_use, idle),
        Some(LockReason::ScreenLocked)
    );
    assert!(!secrets.is_unlocked());
    // Reading does not count as use; changing does.
    secrets.opened(unlock(&dir, "correct horse battery", &NoFido).unwrap());
    let used = secrets.last_use;
    let _ = secrets.vault();
    assert_eq!(secrets.last_use, used);
    std::thread::sleep(Duration::from_millis(2));
    let _ = secrets.vault_mut();
    assert!(secrets.last_use > used);
    let settings = SecretSettings::default();
    assert_eq!(settings.idle(), Duration::from_secs(600));
    assert_eq!(
        SecretSettings {
            lock_after_minutes: 0,
            ..SecretSettings::default()
        }
        .idle(),
        Duration::from_secs(60)
    );
}

/// Attack: the screen locks while an unlock runs (Argon2, the security key); the unlock
/// finishing afterwards must not leave the vault open behind the locked screen.
#[test]
fn a_screen_lock_during_the_unlock_keeps_the_vault_locked() {
    let dir = TempDir::missing("secrets");
    drop(create(&dir, "correct horse battery"));
    let screen = FakeScreen::default();
    let mut secrets = Secrets::new(Some(dir.0.join("vault"))).with_screen(Box::new(screen.clone()));
    // A lock before the unlock started does not count.
    screen.0.store(true, Ordering::Release);
    secrets.begin_unlock();
    assert!(secrets.opened(unlock(&dir, "correct horse battery", &NoFido).unwrap()));
    assert!(secrets.lock());
    // A lock while it ran does.
    secrets.begin_unlock();
    let vault = unlock(&dir, "correct horse battery", &NoFido).unwrap();
    screen.0.store(true, Ordering::Release);
    assert!(!secrets.opened(vault));
    assert!(!secrets.is_unlocked());
    // The next unlock opens it again.
    secrets.begin_unlock();
    assert!(secrets.opened(unlock(&dir, "correct horse battery", &NoFido).unwrap()));
    assert!(secrets.is_unlocked());
    // A screen lock the regular check has not seen yet is not swallowed by an unlock that
    // starts or ends meanwhile: the open vault locks.
    screen.0.store(true, Ordering::Release);
    secrets.begin_unlock();
    assert!(!secrets.is_unlocked());
    secrets.begin_unlock();
    assert!(secrets.opened(unlock(&dir, "correct horse battery", &NoFido).unwrap()));
    screen.0.store(true, Ordering::Release);
    assert!(!secrets.opened(unlock(&dir, "correct horse battery", &NoFido).unwrap()));
    assert!(!secrets.is_unlocked());
}

#[test]
fn names_are_validated_and_case_twins_refused() {
    let dir = TempDir::missing("secrets");
    let mut vault = create(&dir, "correct horse battery");
    assert!(SecretName::new("bad name").is_err());
    vault.put(name("Token"), entry("a")).unwrap();
    assert_eq!(
        vault.put(name("token"), entry("b")).err(),
        Some(Error::NameTaken)
    );
    // The same name replaces, keeping its creation time.
    let created = vault.get(&name("Token")).unwrap().created();
    vault.put(name("Token"), entry("c")).unwrap();
    let token = vault.get(&name("Token")).unwrap();
    assert_eq!(token.value().as_str(), Some("c"));
    assert_eq!(token.created(), created);
    assert_eq!(vault.len(), 1);
    // Entries are checked.
    assert_eq!(
        vault.put(name("empty"), entry("")).err(),
        Some(Error::Entry(EntryError::EmptyValue))
    );
    assert!(vault.remove(&name("Token")).unwrap());
    assert!(!vault.remove(&name("Token")).unwrap());
    assert!(vault.is_empty());
}

#[test]
fn a_failed_write_leaves_the_vault_as_it_was() {
    let dir = TempDir::missing("secrets");
    let mut vault = create(&dir, "correct horse battery");
    vault.put(name("a"), entry("one")).unwrap();
    // The folder is replaced by a file: writing fails (a read-only folder would be made
    // writable again by its owner).
    let moved = dir.0.with_extension("moved");
    std::fs::rename(&dir.0, &moved).unwrap();
    std::fs::write(&dir.0, b"not a folder").unwrap();
    assert!(matches!(
        vault.put(name("b"), entry("two")),
        Err(Error::Io(_))
    ));
    assert!(vault.get(&name("b")).is_none());
    assert!(matches!(
        vault.put(name("a"), entry("changed")),
        Err(Error::Io(_))
    ));
    assert_eq!(vault.get(&name("a")).unwrap().value().as_str(), Some("one"));
    assert!(matches!(vault.remove(&name("a")), Err(Error::Io(_))));
    assert!(vault.get(&name("a")).is_some());
    std::fs::remove_file(&dir.0).unwrap();
    std::fs::rename(&moved, &dir.0).unwrap();
    drop(vault);
    let vault = unlock(&dir, "correct horse battery", &NoFido).unwrap();
    assert_eq!(vault.get(&name("a")).unwrap().value().as_str(), Some("one"));
    assert_eq!(vault.len(), 1);
}

#[test]
fn a_change_by_another_patina_is_not_overwritten() {
    let dir = TempDir::missing("secrets");
    let mut a = create(&dir, "correct horse battery");
    a.put(name("first"), entry("1")).unwrap();
    let mut b = unlock(&dir, "correct horse battery", &NoFido).unwrap();
    a.put(name("from-a"), entry("a")).unwrap();
    assert_eq!(
        b.put(name("from-b"), entry("b")).err(),
        Some(Error::ChangedElsewhere)
    );
    assert!(b.get(&name("from-b")).is_none());
    assert_eq!(
        b.remove(&name("first")).err(),
        Some(Error::ChangedElsewhere)
    );
    assert!(b.get(&name("first")).is_some());
    // The one that wrote last goes on writing.
    a.put(name("again"), entry("x")).unwrap();
    drop((a, b));
    let c = unlock(&dir, "correct horse battery", &NoFido).unwrap();
    let names: Vec<&str> = c.names().map(SecretName::as_str).collect();
    assert_eq!(names, ["again", "first", "from-a"]);
    // A vault whose file was deleted meanwhile does not write a new one either.
    let mut c = c;
    std::fs::remove_file(dir.0.join("vault")).unwrap();
    assert_eq!(
        c.put(name("late"), entry("x")).err(),
        Some(Error::ChangedElsewhere)
    );
}

/// Attack (race): two Patinas write the same vault at the same moment. Each write either
/// lands or is refused (changed elsewhere, or the lock was busy); a write that reported success is never lost.
#[test]
fn two_writers_at_once_never_lose_a_change() {
    let dir = TempDir::missing("secrets");
    drop(create(&dir, "correct horse battery"));
    for round in 0..12 {
        let a = unlock(&dir, "correct horse battery", &NoFido).unwrap();
        let b = unlock(&dir, "correct horse battery", &NoFido).unwrap();
        let start = Arc::new(std::sync::Barrier::new(2));
        let write = |mut vault: Vault, who: &'static str| {
            let start = start.clone();
            std::thread::spawn(move || {
                start.wait();
                let key = name(&format!("{who}-{round}"));
                let result = vault.put(key.clone(), entry(who));
                (key, result)
            })
        };
        let one = write(a, "a");
        let two = write(b, "b");
        let results = [one.join().unwrap(), two.join().unwrap()];
        let now = unlock(&dir, "correct horse battery", &NoFido).unwrap();
        for (key, result) in &results {
            match result {
                Ok(()) => assert!(now.get(key).is_some(), "round {round}: {key} was lost"),
                // Refused: the other writer held the lock at that moment, or had written first.
                Err(err) => assert!(
                    matches!(
                        err,
                        Error::ChangedElsewhere | Error::Io(io::ErrorKind::WouldBlock)
                    ),
                    "round {round}: {err:?}"
                ),
            }
        }
        assert!(results.iter().any(|(_, result)| result.is_ok()));
    }
    // The lock is held by someone else: nothing is written.
    let mut vault = unlock(&dir, "correct horse battery", &NoFido).unwrap();
    let held = crate::instance::lock(&dir.0.join("vault.lock")).unwrap();
    assert_eq!(
        vault.put(name("blocked"), entry("x")),
        Err(Error::Io(io::ErrorKind::WouldBlock))
    );
    drop(held);
    assert!(vault.get(&name("blocked")).is_none());
    vault.put(name("blocked"), entry("x")).unwrap();
}

/// Attack: the vault file is swapped for a link (to another vault, or to a file the attacker
/// wants overwritten) or for a FIFO. Nothing is read through the link, nothing is written
/// through it, and a FIFO never makes the unlock wait.
#[test]
fn a_linked_or_special_vault_file_is_never_used() {
    let dir = TempDir::missing("secrets");
    let path = dir.0.join("vault");
    let mut vault = create(&dir, "correct horse battery");
    vault.put(name("a"), entry("one")).unwrap();
    let real = dir.0.join("real-vault");
    std::fs::rename(&path, &real).unwrap();
    std::os::unix::fs::symlink(&real, &path).unwrap();
    assert_eq!(
        unlock(&dir, "correct horse battery", &NoFido).err(),
        Some(Error::Format)
    );
    assert!(!exists(&path));
    // A write of the open vault meets the link: refused, the link's target untouched.
    let before = std::fs::read(&real).unwrap();
    assert_eq!(
        vault.put(name("b"), entry("two")).err(),
        Some(Error::Format)
    );
    assert_eq!(std::fs::read(&real).unwrap(), before);
    assert!(std::fs::symlink_metadata(&path)
        .unwrap()
        .file_type()
        .is_symlink());
    // A FIFO in its place: refused at once (no writer ever comes).
    std::fs::remove_file(&path).unwrap();
    let fifo = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a valid C string for the duration of the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let started = std::time::Instant::now();
    assert_eq!(
        unlock(&dir, "correct horse battery", &NoFido).err(),
        Some(Error::Format)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_linked_folder_is_refused() {
    let dir = TempDir::new();
    let real = dir.0.join("real");
    std::fs::create_dir(&real).unwrap();
    let link = dir.0.join("secrets");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let made = Vault::create_with(
        &link.join("vault"),
        &pw("correct horse battery"),
        SecondFactor::None,
        &TEST_POLICY,
    );
    assert!(matches!(made, Err(Error::Io(_))), "{made:?}");
    assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0);
}

#[test]
fn a_security_key_is_needed_besides_the_password() {
    let dir = TempDir::missing("secrets");
    let path = dir.0.join("vault");
    let key = FakeKey::new(7);
    let mut vault = Vault::create_with(
        &path,
        &pw("correct horse battery"),
        SecondFactor::SecurityKey {
            fido: &key,
            pin: None,
        },
        &TEST_POLICY,
    )
    .unwrap();
    // Making the credential and its first answer: two touches.
    assert_eq!(key.touches.load(Ordering::Relaxed), 2);
    assert!(vault.has_security_key());
    assert_eq!(vault.credential(), Some(key.credential.clone()));
    vault.put(name("a"), entry("with key")).unwrap();
    drop(vault);
    // Password and key: opens (one touch).
    let vault = unlock(&dir, "correct horse battery", &key).unwrap();
    assert_eq!(key.touches.load(Ordering::Relaxed), 3);
    assert_eq!(
        vault.get(&name("a")).unwrap().value().as_str(),
        Some("with key")
    );
    // A fresh touch for "confirm + touch".
    vault.touch(&key).unwrap();
    assert_eq!(key.touches.load(Ordering::Relaxed), 4);
    key.refuse.store(true, Ordering::Relaxed);
    assert_eq!(
        vault.touch(&key).err(),
        Some(Error::Fido(FidoError::NotConfirmed))
    );
    key.refuse.store(false, Ordering::Relaxed);
    drop(vault);
    // Without the key, with another key, without a touch, with a wrong password.
    assert_eq!(
        unlock(&dir, "correct horse battery", &NoFido).err(),
        Some(Error::Fido(FidoError::ToolsMissing))
    );
    let other = FakeKey::new(8);
    assert_eq!(
        unlock(&dir, "correct horse battery", &other).err(),
        Some(Error::Fido(FidoError::NotConfirmed))
    );
    key.refuse.store(true, Ordering::Relaxed);
    assert_eq!(
        unlock(&dir, "correct horse battery", &key).err(),
        Some(Error::Fido(FidoError::NotConfirmed))
    );
    key.refuse.store(false, Ordering::Relaxed);
    assert_eq!(
        unlock(&dir, "correct horse batterX", &key).err(),
        Some(Error::Unlock)
    );
    // A key that answers differently (same credential, other secret): the file does not open.
    let mut liar = FakeKey::new(7);
    liar.secret = [9; 32];
    assert_eq!(
        unlock(&dir, "correct horse battery", &liar).err(),
        Some(Error::Unlock)
    );
}

#[test]
fn the_password_and_the_security_key_can_be_changed() {
    let dir = TempDir::missing("secrets");
    let key = FakeKey::new(7);
    let mut vault = create(&dir, "first password");
    vault.put(name("a"), entry("kept")).unwrap();
    // A wrong current password is refused.
    let wrong = vault.rekey_request(
        pw("not the password"),
        pw("second password"),
        FactorChange::Keep,
    );
    assert_eq!(wrong.derive(&key, None).err(), Some(Error::Unlock));
    let short = vault.rekey_request(pw("first password"), pw("short"), FactorChange::Keep);
    assert_eq!(
        short.derive(&key, None).err(),
        Some(Error::PasswordTooShort)
    );
    // New password, add the key.
    let mut request = vault.rekey_request(
        pw("first password"),
        pw("second password"),
        FactorChange::Add,
    );
    request.policy = TEST_POLICY;
    let new = request.derive(&key, None).unwrap();
    vault.apply_rekey(new).unwrap();
    assert!(vault.has_security_key());
    drop(vault);
    assert_eq!(
        unlock(&dir, "first password", &key).err(),
        Some(Error::Unlock)
    );
    let mut vault = unlock(&dir, "second password", &key).unwrap();
    assert_eq!(
        vault.get(&name("a")).unwrap().value().as_str(),
        Some("kept")
    );
    // Keep the key, new password: the key is still needed.
    let mut request = vault.rekey_request(
        pw("second password"),
        pw("third password"),
        FactorChange::Keep,
    );
    request.policy = TEST_POLICY;
    vault
        .apply_rekey(request.derive(&key, None).unwrap())
        .unwrap();
    drop(vault);
    assert!(unlock(&dir, "third password", &NoFido).is_err());
    let mut vault = unlock(&dir, "third password", &key).unwrap();
    // A rekey that cannot be written (the file changed meanwhile) leaves the vault as it was.
    let mut request = vault.rekey_request(
        pw("third password"),
        pw("fourth password"),
        FactorChange::Keep,
    );
    request.policy = TEST_POLICY;
    let new = request.derive(&key, None).unwrap();
    let mut other = unlock(&dir, "third password", &key).unwrap();
    other.put(name("b"), entry("from the other")).unwrap();
    assert_eq!(vault.apply_rekey(new).err(), Some(Error::ChangedElsewhere));
    drop((vault, other));
    let mut vault = unlock(&dir, "third password", &key).unwrap();
    // Remove the key.
    let mut request = vault.rekey_request(
        pw("third password"),
        pw("third password"),
        FactorChange::Remove,
    );
    request.policy = TEST_POLICY;
    vault
        .apply_rekey(request.derive(&key, None).unwrap())
        .unwrap();
    assert!(!vault.has_security_key());
    drop(vault);
    let vault = unlock(&dir, "third password", &NoFido).unwrap();
    assert_eq!(
        vault.get(&name("a")).unwrap().value().as_str(),
        Some("kept")
    );
}

#[test]
fn the_libfido2_tools_set_up_and_unlock_a_vault() {
    let dir = TempDir::missing("secrets");
    let tools = FakeTools::new(ONE_KEY);
    let soft = SoftKey::new();
    tools.set("fido2-cred.out", &soft.cred_output(&CHALLENGE));
    let answer = [0x24u8; 32];
    tools.set(
        "fido2-assert.out",
        &soft.assert_output(&CHALLENGE, 0x01, Some(&answer)),
    );
    let cli = tools.cli();
    let mut vault = Vault::create_with(
        &dir.0.join("vault"),
        &pw("correct horse battery"),
        SecondFactor::SecurityKey {
            fido: &cli,
            pin: None,
        },
        &TEST_POLICY,
    )
    .unwrap();
    assert_eq!(vault.credential(), Some(soft.credential()));
    vault.put(name("a"), entry("through the tools")).unwrap();
    drop(vault);
    let vault = unlock(&dir, "correct horse battery", &cli).unwrap();
    assert_eq!(
        vault.get(&name("a")).unwrap().value().as_str(),
        Some("through the tools")
    );
    drop(vault);
    // No touch.
    tools.set("fido2-assert.fail", "");
    assert_eq!(
        unlock(&dir, "correct horse battery", &cli).err(),
        Some(Error::Fido(FidoError::NotConfirmed))
    );
    // The tools are gone.
    std::fs::remove_file(tools.path("fido2-assert")).unwrap();
    assert_eq!(
        Fido2Cli::find_in(Some(tools.dir.0.as_os_str())).err(),
        Some(FidoError::ToolsMissing)
    );
}

#[test]
fn errors_name_no_values() {
    for err in [
        Error::Unlock,
        Error::Fido(FidoError::ToolsMissing),
        Error::Io(io::ErrorKind::PermissionDenied),
        Error::Name(NameError::BadCharacter),
        Error::Entry(EntryError::ValueTooLong),
    ] {
        assert!(!err.to_string().is_empty());
    }
    assert!(Error::Fido(FidoError::ToolsMissing)
        .to_string()
        .contains("sudo apt install fido2-tools"));
}

#[test]
fn the_real_vault_path_is_off_in_tests() {
    assert_eq!(default_path(), None);
    let secrets = Secrets::new(default_path());
    assert!(!secrets.exists() && !secrets.is_unlocked() && secrets.path().is_none());
}

#[test]
fn values_live_in_locked_memory_where_the_limit_allows() {
    let dir = TempDir::missing("secrets");
    let mut vault = create(&dir, "correct horse battery");
    vault.put(name("a"), entry("locked")).unwrap();
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes into the struct.
    unsafe { libc::getrlimit(libc::RLIMIT_MEMLOCK, &mut limit) };
    if limit.rlim_cur >= 4 << 20 {
        assert!(vault.get(&name("a")).unwrap().value().is_locked());
        assert!(vault.key.is_locked());
    }
}

#[test]
fn concurrent_flags_are_not_shared_between_vault_holders() {
    // Two holders, two screens: a lock seen by one is not taken from the other.
    let a = FakeScreen(Arc::new(AtomicBool::new(false)));
    let b = FakeScreen(Arc::new(AtomicBool::new(false)));
    let dir = TempDir::missing("secrets");
    let mut one = Secrets::new(None).with_screen(Box::new(a.clone()));
    let mut two = Secrets::new(None).with_screen(Box::new(b.clone()));
    one.opened(create(&dir, "correct horse battery"));
    two.opened(unlock(&dir, "correct horse battery", &NoFido).unwrap());
    a.0.store(true, Ordering::Release);
    let idle = Duration::from_secs(600);
    assert_eq!(
        one.tick_at(one.last_use, idle),
        Some(LockReason::ScreenLocked)
    );
    assert_eq!(two.tick_at(two.last_use, idle), None);
}

#[test]
fn every_text_has_a_german_translation() {
    for source in [
        include_str!("mod.rs"),
        include_str!("model.rs"),
        include_str!("name.rs"),
        include_str!("fido.rs"),
        include_str!("format.rs"),
        include_str!("kdf.rs"),
        include_str!("lock.rs"),
        include_str!("memory.rs"),
    ] {
        crate::i18n::tests::assert_translated(source);
    }
}

/// The upgrade page promises that the vault file of 2.x, copied into the data folder of 3.0,
/// opens with the same password (the fixture is what 2.4.0 wrote: Argon2id 512 MiB, 3 passes).
#[test]
fn the_vault_of_2_4_opens_in_3_0_with_its_password() {
    let dir = TempDir::new();
    let file = dir.0.join("vault");
    let old = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/upgrade/2.4.x/data/secrets/vault");
    std::fs::copy(old, &file).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        Vault::unlock(&file, &pw("fixture passphrase 2.5"), &NoFido).err(),
        Some(Error::Unlock)
    );
    let vault = Vault::unlock(&file, &pw("fixture passphrase 2.4"), &NoFido).unwrap();
    assert_eq!(vault.len(), 4, "{vault:?}");
    // What a successful open may have rewritten (stronger parameters) is still this vault.
    drop(vault);
    let again = Vault::unlock(&file, &pw("fixture passphrase 2.4"), &NoFido).unwrap();
    assert_eq!(again.len(), 4);
}
