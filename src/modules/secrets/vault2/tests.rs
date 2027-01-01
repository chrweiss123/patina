// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of the vault format 2: round trips, every kind of tampering, downgrade and
//! rollback, locks and factors, backups, the import. Small Argon2id parameters (`TEST_POLICY`),
//! except where the real floors are the subject.

use std::sync::Arc;

use super::super::vault::{Approval, Entry, NewEntry, NoFido, Password, SecretName, SecretValue};
use super::aead::{self, Cipher, Context};
use super::format::{self, FactorKind, FactorRef};
use super::kdf::{self, KdfParams, Policy};
use super::locks::{FactorError, FactorSecret, FactorSource, NewFactor, NoFactors};
use super::vault::{
    open_bytes, ChangeOptions, Credential, Env, KeyringState, LockType, OpenOptions, Phase,
    Progress, Vault,
};
use super::{
    inspect_legacy, migrate_legacy, BackupLocks, CounterStore, Error, MemoryCounters, RecoveryCode,
    RestoreOptions,
};
use crate::test_dir::TempDir;

const TEST_POLICY: Policy = Policy {
    floor: KdfParams {
        mem_kib: 64,
        passes: 1,
        lanes: 1,
    },
    ceiling: KdfParams {
        mem_kib: 4096,
        passes: 4,
        lanes: 4,
    },
};
const SMALL: KdfParams = KdfParams {
    mem_kib: 64,
    passes: 1,
    lanes: 1,
};
const STRONGER: KdfParams = KdfParams {
    mem_kib: 128,
    passes: 2,
    lanes: 2,
};

fn pw(text: &str) -> Password {
    Password::new(text.as_bytes())
}

fn env() -> (Env, Arc<MemoryCounters>) {
    let counters = Arc::new(MemoryCounters::default());
    (Env::new(TEST_POLICY, counters.clone()), counters)
}

fn name(text: &str) -> SecretName {
    SecretName::new(text).unwrap()
}

fn new_entry(value: &str) -> NewEntry {
    NewEntry {
        value: SecretValue::new(value.as_bytes()),
        user: Some("admin".into()),
        note: "a note\nwith two lines".into(),
        approval: Approval::Confirm,
        used_in: vec!["db.example.com".into()],
    }
}

/// A source of second factors: descriptor to secret.
struct Fake(Vec<(Vec<u8>, [u8; 32])>);

impl FactorSource for Fake {
    fn secret(&self, factor: &FactorRef) -> Result<FactorSecret, FactorError> {
        self.0
            .iter()
            .find(|(descriptor, _)| *descriptor == factor.descriptor)
            .map(|(_, secret)| FactorSecret::new(secret))
            .ok_or(FactorError::Unavailable)
    }
}

fn key(tag: u8) -> NewFactor {
    NewFactor {
        reference: FactorRef {
            kind: FactorKind::Fido2HmacSecret,
            descriptor: vec![tag; 40],
        },
        secret: FactorSecret::new(&[tag; 32]),
    }
}

fn source(tags: &[u8]) -> Fake {
    Fake(tags.iter().map(|t| (vec![*t; 40], [*t; 32])).collect())
}

const PASSWORD: &str = "correct horse battery";

struct Fixture {
    dir: TempDir,
    env: Env,
    counters: Arc<MemoryCounters>,
}

impl Fixture {
    fn new() -> Fixture {
        let (env, counters) = env();
        Fixture {
            dir: TempDir::new(),
            env,
            counters,
        }
    }

    fn path(&self) -> std::path::PathBuf {
        self.dir.0.join("secrets").join("vault2")
    }

    fn create(&self, cipher: Cipher) -> (Vault, RecoveryCode) {
        Vault::create(
            self.env.clone(),
            &self.path(),
            &pw(PASSWORD),
            cipher,
            SMALL,
            None,
            "",
        )
        .expect("create")
    }

    fn open(&self) -> Result<Vault, Error> {
        self.open_with(&pw(PASSWORD), OpenOptions::default())
    }

    fn open_with(&self, password: &Password, options: OpenOptions) -> Result<Vault, Error> {
        Vault::open(
            self.env.clone(),
            &self.path(),
            Credential::Password {
                password,
                factors: &NoFactors,
            },
            options,
        )
    }
}

fn values(vault: &Vault) -> Vec<(String, Vec<u8>, Option<String>, String)> {
    vault
        .entries()
        .map(|(n, e)| {
            (
                n.to_string(),
                e.value().as_bytes().to_vec(),
                e.user().map(str::to_owned),
                e.note().to_owned(),
            )
        })
        .collect()
}

// ----- round trips --------------------------------------------------------------------------

#[test]
fn every_cipher_round_trips_and_opens_with_password_and_recovery_code() {
    for cipher in Cipher::ALL {
        let fx = Fixture::new();
        let (mut vault, code) = fx.create(cipher);
        vault.put(name("db-prod"), new_entry("pw-1")).unwrap();
        vault
            .put(name("api.token"), new_entry("tok\u{0}en\u{ff}"))
            .unwrap();
        let before = values(&vault);
        assert_eq!(vault.status().cipher, cipher);
        drop(vault);

        let again = fx.open().unwrap();
        assert_eq!(values(&again), before, "{cipher:?}");
        let e = again.get(&name("db-prod")).unwrap();
        assert_eq!(
            (e.approval(), e.used_in()),
            (Approval::Confirm, &["db.example.com".to_owned()][..])
        );
        drop(again);

        let by_code = Vault::open(
            fx.env.clone(),
            &fx.path(),
            Credential::Recovery(&code),
            OpenOptions::default(),
        )
        .unwrap();
        assert_eq!(values(&by_code), before);
        // Wrong password, wrong code: the same error.
        assert_eq!(
            fx.open_with(&pw("correct horse batterz"), OpenOptions::default())
                .err(),
            Some(Error::Unlock)
        );
        let other = RecoveryCode::generate().unwrap();
        let wrong = Vault::open(
            fx.env.clone(),
            &fx.path(),
            Credential::Recovery(&other),
            OpenOptions::default(),
        );
        assert_eq!(wrong.err(), Some(Error::Unlock));
    }
}

#[test]
fn files_and_folders_are_private_and_the_vault_never_prints_secrets() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(Cipher::XChaCha20Poly1305);
    vault
        .put(name("one"), new_entry("hunter2-very-secret"))
        .unwrap();
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&fx.path()), 0o600);
    assert_eq!(mode(fx.path().parent().unwrap()), 0o700);
    let shown = format!(
        "{vault:?} {:?} {:?} {:?}",
        vault.status(),
        code,
        FactorSecret::new(&[7; 32])
    );
    assert!(
        !shown.contains("hunter2") && !shown.contains(&*code.to_text()),
        "{shown}"
    );
    // Nothing of the content or the names is in the file.
    let file = std::fs::read(fx.path()).unwrap();
    for needle in ["hunter2", "admin", "db.example.com", "one", "a note"] {
        assert!(
            !file.windows(needle.len()).any(|w| w == needle.as_bytes()),
            "{needle}"
        );
    }
    for error in [
        Error::Unlock,
        Error::Rollback {
            file: 1,
            keyring: 2,
        },
        Error::Params,
    ] {
        assert!(!error.to_string().contains("hunter2"));
    }
}

#[test]
fn the_counter_grows_with_every_write_and_the_keyring_follows() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    let first = vault.status().counter;
    vault.put(name("a"), new_entry("1")).unwrap();
    vault.put(name("a"), new_entry("2")).unwrap();
    vault.remove(&name("a")).unwrap();
    let status = vault.status();
    assert_eq!(status.counter, first + 3);
    assert_eq!(status.keyring, KeyringState::Present(status.counter));
    let remembered = fx.counters.get(&status.vault_id).unwrap().unwrap();
    assert_eq!(
        (remembered.counter, remembered.mem_kib, remembered.passes),
        (status.counter, 64, 1)
    );
}

#[test]
fn another_writer_is_noticed_and_nothing_is_overwritten() {
    let fx = Fixture::new();
    let (mut first, _) = fx.create(Cipher::XChaCha20Poly1305);
    let mut second = fx.open().unwrap();
    first.put(name("from-first"), new_entry("1")).unwrap();
    assert_eq!(
        second.put(name("from-second"), new_entry("2")).err(),
        Some(Error::ChangedElsewhere)
    );
    assert!(fx.open().unwrap().get(&name("from-first")).is_some());
}

#[test]
fn names_and_entries_are_checked() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("Token"), new_entry("1")).unwrap();
    assert_eq!(
        vault.put(name("token"), new_entry("1")).err(),
        Some(Error::NameTaken)
    );
    assert!(matches!(
        vault.put(name("x"), new_entry("")).err(),
        Some(Error::Entry(_))
    ));
    assert_eq!(vault.remove(&name("nope")), Ok(false));
}

// ----- tampering ----------------------------------------------------------------------------

fn sample_file(cipher: Cipher) -> (Vec<u8>, RecoveryCode, Fixture) {
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(cipher);
    vault.put(name("one"), new_entry("first value")).unwrap();
    vault.put(name("two"), new_entry("second value")).unwrap();
    vault.add_factor_lock(key(1), "key").unwrap();
    drop(vault);
    (std::fs::read(fx.path()).unwrap(), code, fx)
}

fn opens(file: &[u8], env: &Env, how: &Credential<'_>) -> Result<(), Error> {
    open_bytes(file, env, how).map(|_| ())
}

#[test]
fn a_changed_byte_anywhere_is_refused() {
    for cipher in Cipher::ALL {
        let (file, code, fx) = sample_file(cipher);
        let factors = source(&[1]);
        let password = pw(PASSWORD);
        for credential in [
            Credential::Password {
                password: &password,
                factors: &factors,
            },
            Credential::Recovery(&code),
        ] {
            opens(&file, &fx.env, &credential).expect("the original opens");
            for at in 0..file.len() {
                let mut bad = file.clone();
                bad[at] ^= 0x01;
                assert!(
                    opens(&bad, &fx.env, &credential).is_err(),
                    "{cipher:?}: byte {at} of {}",
                    file.len()
                );
            }
        }
    }
}

#[test]
fn a_truncated_or_extended_file_is_refused() {
    let (file, code, fx) = sample_file(Cipher::Cascade);
    let credential = Credential::Recovery(&code);
    for len in 0..file.len() {
        assert!(
            opens(&file[..len], &fx.env, &credential).is_err(),
            "cut at {len}"
        );
    }
    for extra in [&[0u8][..], &[0u8; 64], &file[..16]] {
        let mut bad = file.clone();
        bad.extend_from_slice(extra);
        assert!(opens(&bad, &fx.env, &credential).is_err());
    }
}

/// The positions of the records in a file: (offset of the length field, total size).
fn record_spans(file: &[u8]) -> Vec<(usize, usize)> {
    let parsed = format::parse(file, &TEST_POLICY).unwrap();
    let mut at = parsed.body.len();
    // The records are the last part of the body: walk back from the seal.
    let mut spans = Vec::new();
    for record in parsed.records.iter().rev() {
        let size = 4 + 16 + record.sealed.len();
        at -= size;
        spans.push((at, size));
    }
    spans.reverse();
    spans
}

#[test]
fn records_cannot_be_swapped_dropped_or_copied() {
    let (file, code, fx) = sample_file(Cipher::XChaCha20Poly1305);
    let credential = Credential::Recovery(&code);
    let spans = record_spans(&file);
    assert_eq!(spans.len(), 2);
    let (a, b) = (spans[0], spans[1]);
    // Swapped places.
    let mut swapped = file[..a.0].to_vec();
    swapped.extend_from_slice(&file[b.0..b.0 + b.1]);
    swapped.extend_from_slice(&file[a.0..a.0 + a.1]);
    swapped.extend_from_slice(&file[b.0 + b.1..]);
    assert_eq!(swapped.len(), file.len());
    assert!(opens(&swapped, &fx.env, &credential).is_err());
    // The id of one with the content of the other (what a splice would try).
    let mut spliced = file.clone();
    let (ida, idb) = (a.0 + 4..a.0 + 20, b.0 + 4..b.0 + 20);
    let id_b = file[idb.clone()].to_vec();
    spliced[ida].copy_from_slice(&id_b);
    assert!(opens(&spliced, &fx.env, &credential).is_err());
    // One dropped (the counts then disagree), one duplicated.
    let mut dropped = file[..b.0].to_vec();
    dropped.extend_from_slice(&file[b.0 + b.1..]);
    assert!(opens(&dropped, &fx.env, &credential).is_err());
    let mut twice = file[..b.0 + b.1].to_vec();
    twice.extend_from_slice(&file[b.0..b.0 + b.1]);
    twice.extend_from_slice(&file[b.0 + b.1..]);
    assert!(opens(&twice, &fx.env, &credential).is_err());
}

#[test]
fn a_sealed_blob_belongs_to_its_place_its_key_and_its_cipher() {
    let vault_id = [1u8; 16];
    let id = [2u8; 16];
    let master = [9u8; 32];
    let plain = vec![0x5a; 256];
    for cipher in Cipher::ALL {
        let ctx = Context {
            vault_id: &vault_id,
            id: &id,
            aad: b"aad",
        };
        let sealed = aead::seal(cipher, &master, &ctx, &plain).unwrap();
        assert_eq!(sealed.len(), cipher.sealed_len(plain.len()));
        assert_eq!(
            &**aead::open(cipher, &master, &ctx, &sealed).unwrap(),
            &plain[..]
        );
        // Another key, another id, another vault, another aad: all refused.
        assert!(aead::open(cipher, &[8u8; 32], &ctx, &sealed).is_err());
        let other_id = Context {
            id: &[3u8; 16],
            ..ctx
        };
        assert!(aead::open(cipher, &master, &other_id, &sealed).is_err());
        let other_vault = Context {
            vault_id: &[4u8; 16],
            ..ctx
        };
        assert!(aead::open(cipher, &master, &other_vault, &sealed).is_err());
        let other_aad = Context { aad: b"aae", ..ctx };
        assert!(aead::open(cipher, &master, &other_aad, &sealed).is_err());
        // Two seals of the same plaintext differ everywhere (fresh salt and nonce).
        let again = aead::seal(cipher, &master, &ctx, &plain).unwrap();
        assert_ne!(sealed[..32], again[..32]);
        assert_ne!(sealed[sealed.len() - 64..], again[again.len() - 64..]);
        for other in Cipher::ALL.into_iter().filter(|c| *c != cipher) {
            assert!(aead::open(other, &master, &ctx, &sealed).is_err());
        }
    }
}

#[test]
fn the_cipher_layers_of_the_cascade_have_independent_keys() {
    let ctx = Context {
        vault_id: &[1; 16],
        id: &[2; 16],
        aad: b"",
    };
    let salt = [7u8; 32];
    let keys: Vec<_> = [&b"enc"[..], b"enc-inner", b"enc-outer", b"commit"]
        .iter()
        .map(|purpose| *aead::subkey(&[9u8; 32], &salt, &ctx, purpose))
        .collect();
    for i in 0..keys.len() {
        for j in i + 1..keys.len() {
            assert_ne!(keys[i], keys[j]);
        }
    }
    // Each layer alone is not enough: stripping the outer layer with the right key leaves the
    // inner ciphertext, which does not open as plaintext.
    let sealed = aead::seal(Cipher::Cascade, &[9u8; 32], &ctx, &[1u8; 256]).unwrap();
    let ciphertext = &sealed[32 + 36 + 4..sealed.len() - 64];
    assert_eq!(ciphertext.len(), 256 + 32);
    assert_ne!(&ciphertext[..256], &[1u8; 256][..]);
}

#[test]
fn the_commitment_is_checked_before_the_cipher() {
    // A blob whose ciphertext is changed AND whose commitment is made valid for the change
    // still fails (the tag of the cipher), and one with a changed commitment fails at once.
    let ctx = Context {
        vault_id: &[1; 16],
        id: &[2; 16],
        aad: b"x",
    };
    let master = [9u8; 32];
    let sealed = aead::seal(Cipher::XChaCha20Poly1305, &master, &ctx, &[3u8; 256]).unwrap();
    let mut forged = sealed.clone();
    let at = 32 + 24 + 4 + 5;
    forged[at] ^= 1;
    let commit_key = aead::subkey(&master, &sealed[..32], &ctx, b"commit");
    let tag = super::crypto::hmac_sha512(
        &*commit_key,
        &[
            b"patina vault v2 commitment\0",
            &1u64.to_be_bytes(),
            b"x",
            &forged[..32],
            &forged[32..56],
            &(272u32).to_be_bytes(),
            &forged[60..60 + 272],
        ],
    );
    let end = forged.len();
    forged[end - 64..].copy_from_slice(&tag);
    // The commitment is valid now, yet the blob is refused: the cipher's own tag.
    assert!(aead::open(Cipher::XChaCha20Poly1305, &master, &ctx, &forged).is_err());
    // And the unchanged blob opens, so the forged commitment above was the right one.
    assert!(aead::open(Cipher::XChaCha20Poly1305, &master, &ctx, &sealed).is_ok());
}

// ----- parameters: floors, ceilings, marks ----------------------------------------------------

#[test]
fn the_floors_and_ceilings_are_enforced() {
    let p = Policy::CURRENT;
    let k = |mem_kib, passes, lanes| KdfParams {
        mem_kib,
        passes,
        lanes,
    };
    assert!(p.acceptable(k(64 * 1024, 3, 1)));
    for bad in [
        k(64 * 1024 - 1, 3, 1),
        k(64 * 1024, 2, 1),
        k(64 * 1024, 3, 0),
        k(4 * 1024 * 1024 + 1, 3, 1),
        k(64 * 1024, 17, 1),
        k(64 * 1024, 3, 9),
        k(u32::MAX, u32::MAX, u32::MAX),
    ] {
        assert!(!p.acceptable(bad), "{bad:?}");
    }
    assert!(p.acceptable(k(4 * 1024 * 1024, 16, 8)));
    // The presets are what the order says, and acceptable.
    let lanes = super::lanes_here();
    assert!((1..=4).contains(&lanes));
    for (preset, mem, passes) in [
        (super::Preset::Standard, 256, 3),
        (super::Preset::High, 1024, 4),
        (super::Preset::Maximum, 2048, 6),
    ] {
        assert_eq!(preset.params(lanes), k(mem * 1024, passes, lanes));
        assert!(p.acceptable(preset.params(lanes)));
    }
    assert_eq!(super::Preset::DEFAULT, super::Preset::High);
}

#[test]
fn the_real_floor_is_accepted_to_create_and_below_it_is_refused() {
    let (_, counters) = env();
    let real = Env::new(Policy::CURRENT, counters);
    let dir = TempDir::new();
    let floor = KdfParams {
        mem_kib: 64 * 1024,
        passes: 3,
        lanes: 1,
    };
    let path = dir.0.join("vault2");
    let (vault, _) = Vault::create(
        real.clone(),
        &path,
        &pw(PASSWORD),
        Cipher::Cascade,
        floor,
        None,
        "",
    )
    .unwrap();
    drop(vault);
    for weak in [
        KdfParams {
            mem_kib: 64 * 1024 - 1,
            ..floor
        },
        KdfParams { passes: 2, ..floor },
        SMALL,
    ] {
        let other = dir.0.join("weak");
        let result = Vault::create(
            real.clone(),
            &other,
            &pw(PASSWORD),
            Cipher::Cascade,
            weak,
            None,
            "",
        );
        assert_eq!(result.err(), Some(Error::Params), "{weak:?}");
        assert!(!other.exists());
    }
    // A file written with weak parameters is refused on read, before any key work.
    let (file, _, fx) = sample_file(Cipher::XChaCha20Poly1305);
    assert_eq!(
        format::parse(&file, &Policy::CURRENT).err(),
        Some(Error::Params)
    );
    drop(fx);
}

#[test]
fn memory_that_the_machine_cannot_give_is_refused_not_allocated() {
    let huge = KdfParams {
        mem_kib: u32::MAX,
        passes: 3,
        lanes: 1,
    };
    assert!(matches!(kdf::check_memory(huge), Err(Error::Memory { .. })));
    let wide = Policy {
        floor: TEST_POLICY.floor,
        ceiling: KdfParams {
            mem_kib: u32::MAX,
            passes: 4,
            lanes: 4,
        },
    };
    assert!(matches!(
        kdf::derive(&pw(PASSWORD), &[0; 32], huge, &wide),
        Err(Error::Memory { .. })
    ));
    let shown = Error::Memory {
        needed_mib: 4096,
        available_mib: Some(1000),
    }
    .to_string();
    assert!(shown.contains("4096") && shown.contains("1000"), "{shown}");
}

#[test]
fn calibration_measures_a_run_and_refuses_parameters_outside_the_limits() {
    let took = kdf::calibrate(STRONGER, &TEST_POLICY).unwrap();
    assert!(took.as_nanos() > 0);
    assert_eq!(
        kdf::calibrate(
            KdfParams {
                mem_kib: 1,
                passes: 1,
                lanes: 1
            },
            &TEST_POLICY
        )
        .err(),
        Some(Error::Params)
    );
}

#[test]
fn weaker_parameters_need_the_users_say_so_and_lower_the_mark() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    vault
        .change_password(
            Some(&pw(PASSWORD)),
            &pw(PASSWORD),
            STRONGER,
            &NoFactors,
            ChangeOptions::default(),
        )
        .unwrap();
    assert_eq!(
        (vault.status().mark_mem_kib, vault.status().mark_passes),
        (128, 2)
    );
    let weaker = vault.change_password(
        Some(&pw(PASSWORD)),
        &pw(PASSWORD),
        SMALL,
        &NoFactors,
        ChangeOptions::default(),
    );
    assert_eq!(weaker.err(), Some(Error::Downgrade));
    let on_purpose = ChangeOptions {
        allow_weaker: true,
        ..Default::default()
    };
    vault
        .change_password(
            Some(&pw(PASSWORD)),
            &pw(PASSWORD),
            SMALL,
            &NoFactors,
            on_purpose,
        )
        .unwrap();
    assert_eq!(
        (vault.status().mark_mem_kib, vault.status().mark_passes),
        (64, 1)
    );
    drop(vault);
    assert!(fx.open().is_ok());
}

#[test]
fn a_vault_with_weaker_parameters_than_the_keyring_remembers_is_refused() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    let id = vault.status().vault_id;
    vault.put(name("a"), new_entry("1")).unwrap();
    drop(vault);
    // The keyring has seen stronger parameters (an older, stronger file existed).
    let mark = fx.counters.get(&id).unwrap().unwrap();
    fx.counters
        .set(
            &id,
            super::Mark {
                mem_kib: 4096,
                passes: 4,
                ..mark
            },
        )
        .unwrap();
    assert_eq!(fx.open().err(), Some(Error::Downgrade));
    assert!(fx
        .open_with(&pw(PASSWORD), OpenOptions { accept_older: true })
        .is_ok());
}

// ----- rollback ------------------------------------------------------------------------------

#[test]
fn an_old_copy_of_the_vault_is_refused_unless_accepted() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("a"), new_entry("1")).unwrap();
    let old = std::fs::read(fx.path()).unwrap();
    vault.put(name("b"), new_entry("2")).unwrap();
    let now = vault.status().counter;
    drop(vault);
    std::fs::write(fx.path(), &old).unwrap();
    let refused = fx.open().err();
    assert!(
        matches!(refused, Some(Error::Rollback { keyring, .. }) if keyring == now),
        "{refused:?}"
    );
    let mut vault = fx
        .open_with(&pw(PASSWORD), OpenOptions { accept_older: true })
        .unwrap();
    assert!(vault.get(&name("b")).is_none());
    // Writing on counts above everything seen: the newer file cannot come back unnoticed.
    vault.put(name("c"), new_entry("3")).unwrap();
    assert!(vault.status().counter > now);
}

#[test]
fn without_a_keyring_the_vault_works_and_says_so() {
    let counters = Arc::new(MemoryCounters::without_keyring());
    let fx = Fixture {
        dir: TempDir::new(),
        env: Env::new(TEST_POLICY, counters.clone()),
        counters,
    };
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("a"), new_entry("1")).unwrap();
    assert!(matches!(vault.status().keyring, KeyringState::Missing(_)));
    drop(vault);
    let vault = fx.open().unwrap();
    assert!(matches!(vault.status().keyring, KeyringState::Missing(_)));
    assert_eq!(vault.len(), 1);
}

#[test]
fn the_counter_lives_in_the_secret_service_and_is_replaced_not_duplicated() {
    let Some(bus) = crate::keyring::tests::start(true) else {
        return;
    };
    let store = super::counter::SecretServiceCounters::at(&bus.address);
    let id = [7u8; 16];
    assert_eq!(store.get(&id).unwrap(), None);
    let mark = super::Mark {
        counter: 5,
        mem_kib: 1 << 20,
        passes: 4,
    };
    store.set(&id, mark).unwrap();
    assert_eq!(store.get(&id).unwrap(), Some(mark));
    let newer = super::Mark { counter: 6, ..mark };
    store.set(&id, newer).unwrap();
    assert_eq!(store.get(&id).unwrap(), Some(newer));
    // Another vault has its own item.
    assert_eq!(store.get(&[8u8; 16]).unwrap(), None);
    // A vault on top of it, end to end.
    let dir = TempDir::new();
    let env = Env::new(TEST_POLICY, Arc::new(store));
    let path = dir.0.join("vault2");
    let (mut vault, _) = Vault::create(
        env.clone(),
        &path,
        &pw(PASSWORD),
        Cipher::Cascade,
        SMALL,
        None,
        "",
    )
    .unwrap();
    vault.put(name("a"), new_entry("1")).unwrap();
    assert_eq!(
        vault.status().keyring,
        KeyringState::Present(vault.status().counter)
    );
}

#[test]
fn a_locked_keyring_is_not_unlocked_for_the_counter() {
    let Some(bus) = crate::keyring::tests::start(true) else {
        return;
    };
    let keyring = crate::keyring::Keyring::at(&bus.address);
    let store = super::counter::SecretServiceCounters::at(&bus.address);
    let id = [9u8; 16];
    let mark = super::Mark {
        counter: 1,
        mem_kib: 1 << 20,
        passes: 4,
    };
    store.set(&id, mark).unwrap();
    keyring
        .connect()
        .unwrap()
        .get_default_collection()
        .unwrap()
        .lock()
        .unwrap();
    // Refused at once, with no prompt (nobody could answer one here).
    assert_eq!(
        store.set(&id, super::Mark { counter: 2, ..mark }),
        Err(super::CounterError::Locked)
    );
}

// ----- locks, factors ------------------------------------------------------------------------

#[test]
fn a_vault_made_with_a_security_key_needs_the_password_and_that_key() {
    let fx = Fixture::new();
    let (vault, _) = Vault::create(
        fx.env.clone(),
        &fx.path(),
        &pw(PASSWORD),
        Cipher::XChaCha20Poly1305,
        SMALL,
        Some(key(5)),
        "blue",
    )
    .unwrap();
    drop(vault);
    let open = |password: &str, factors: &dyn FactorSource| {
        Vault::open(
            fx.env.clone(),
            &fx.path(),
            Credential::Password {
                password: &pw(password),
                factors,
            },
            OpenOptions::default(),
        )
        .map(|_| ())
    };
    assert_eq!(
        open(PASSWORD, &NoFactors),
        Err(Error::Factor(FactorError::Unavailable))
    );
    assert_eq!(
        open(PASSWORD, &source(&[6])),
        Err(Error::Factor(FactorError::Unavailable))
    );
    assert_eq!(
        open("correct horse batterz", &source(&[5])),
        Err(Error::Unlock)
    );
    // The same descriptor with another secret (a different key answering): wrong.
    let imposter = Fake(vec![(vec![5; 40], [6; 32])]);
    assert_eq!(open(PASSWORD, &imposter), Err(Error::Unlock));
    assert_eq!(open(PASSWORD, &source(&[5])), Ok(()));
}

#[test]
fn each_security_key_has_its_own_lock_and_a_lock_can_be_removed() {
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(Cipher::Aes256GcmSiv);
    vault.put(name("a"), new_entry("1")).unwrap();
    let blue = vault.add_factor_lock(key(1), "blue").unwrap();
    let red = vault.add_factor_lock(key(2), "red").unwrap();
    let kinds: Vec<_> = vault.status().locks.iter().map(|l| l.kind).collect();
    assert_eq!(
        kinds
            .iter()
            .filter(|k| matches!(k, LockType::PasswordWithFactor(_)))
            .count(),
        2
    );
    drop(vault);
    let open = |tags: &[u8]| {
        Vault::open(
            fx.env.clone(),
            &fx.path(),
            Credential::Password {
                password: &pw(PASSWORD),
                factors: &source(tags),
            },
            OpenOptions::default(),
        )
    };
    // The plain password lock still works (nobody removed it); so do both keys.
    assert!(open(&[]).is_ok() && open(&[1]).is_ok() && open(&[2]).is_ok());
    let mut vault = open(&[]).unwrap();
    // The session has the password: remove the plain lock, then the red key.
    let plain = vault
        .status()
        .locks
        .iter()
        .find(|l| l.kind == LockType::Password)
        .unwrap()
        .id;
    vault.remove_lock(&plain).unwrap();
    vault.remove_lock(&red).unwrap();
    drop(vault);
    assert_eq!(
        open(&[]).err(),
        Some(Error::Factor(FactorError::Unavailable))
    );
    assert_eq!(
        open(&[2]).err(),
        Some(Error::Factor(FactorError::Unavailable))
    );
    let mut vault = open(&[1]).unwrap();
    assert_eq!(
        vault.remove_lock(&blue).err(),
        Some(Error::LastLock),
        "the last password lock stays"
    );
    assert_eq!(vault.remove_lock(&[0; 16]).err(), Some(Error::NoSuchLock));
    // A vault opened with the recovery code has no password session: a key needs the password.
    drop(vault);
    let mut by_code = Vault::open(
        fx.env.clone(),
        &fx.path(),
        Credential::Recovery(&code),
        OpenOptions::default(),
    )
    .unwrap();
    assert_eq!(
        by_code.add_factor_lock(key(3), "x").err(),
        Some(Error::PasswordNeeded)
    );
}

#[test]
fn at_most_sixteen_locks() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    for tag in 0..14 {
        vault.add_factor_lock(key(tag), "k").unwrap();
    }
    assert_eq!(vault.status().locks.len(), 16);
    assert_eq!(
        vault.add_factor_lock(key(99), "k").err(),
        Some(Error::TooManyLocks)
    );
}

#[test]
fn changing_the_password_seals_the_locks_again_and_keeps_vault_key_and_entries() {
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(Cipher::Cascade);
    vault.put(name("a"), new_entry("1")).unwrap();
    vault.add_factor_lock(key(1), "blue").unwrap();
    let vk = vault.vk.as_slice().to_vec();
    let before = values(&vault);
    assert_eq!(
        vault
            .change_password(
                Some(&pw("not the password")),
                &pw("a new password"),
                SMALL,
                &source(&[1]),
                ChangeOptions::default()
            )
            .err(),
        Some(Error::Unlock)
    );
    assert_eq!(
        vault
            .change_password(
                None,
                &pw("a new password"),
                SMALL,
                &source(&[1]),
                ChangeOptions::default()
            )
            .err(),
        Some(Error::PasswordNeeded)
    );
    assert_eq!(
        vault
            .change_password(
                Some(&pw(PASSWORD)),
                &pw("short"),
                SMALL,
                &source(&[1]),
                ChangeOptions::default()
            )
            .err(),
        Some(Error::PasswordTooShort)
    );
    // The key is not at hand: refused, naming the lock; dropped when allowed.
    let unavailable = vault.change_password(
        Some(&pw(PASSWORD)),
        &pw("a new password"),
        SMALL,
        &NoFactors,
        ChangeOptions::default(),
    );
    assert!(matches!(unavailable, Err(Error::FactorsUnavailable(ids)) if ids.len() == 1));
    let dropped = vault
        .change_password(
            Some(&pw(PASSWORD)),
            &pw("a new password"),
            SMALL,
            &source(&[1]),
            ChangeOptions::default(),
        )
        .unwrap();
    assert!(dropped.is_empty());
    assert_eq!(
        vault.vk.as_slice(),
        &vk[..],
        "re-sealing the locks never changes the vault key"
    );
    drop(vault);
    assert_eq!(
        fx.open().err(),
        Some(Error::Unlock),
        "the old password is void"
    );
    let vault = fx
        .open_with(&pw("a new password"), OpenOptions::default())
        .unwrap();
    assert_eq!(values(&vault), before);
    // The recovery code is not affected.
    drop(vault);
    assert!(Vault::open(
        fx.env.clone(),
        &fx.path(),
        Credential::Recovery(&code),
        OpenOptions::default()
    )
    .is_ok());
    // With the key gone, the lock is dropped on request.
    let mut vault = fx
        .open_with(&pw("a new password"), OpenOptions::default())
        .unwrap();
    let on_request = ChangeOptions {
        drop_unavailable: true,
        ..Default::default()
    };
    let dropped = vault
        .change_password(
            Some(&pw("a new password")),
            &pw("a new password"),
            SMALL,
            &NoFactors,
            on_request,
        )
        .unwrap();
    assert_eq!(dropped.len(), 1);
    assert_eq!(vault.status().locks.len(), 2);
}

#[test]
fn rekey_makes_a_new_vault_key_seals_everything_again_and_voids_the_recovery_code() {
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(Cipher::XChaCha20Poly1305);
    for n in 0..5 {
        vault
            .put(
                name(&format!("secret-{n}")),
                new_entry(&format!("value-{n}")),
            )
            .unwrap();
    }
    let before = values(&vault);
    let old_vk = vault.vk.as_slice().to_vec();
    let old_file = std::fs::read(fx.path()).unwrap();
    let old_counter = vault.status().counter;
    let mut seen: Vec<Progress> = Vec::new();
    let report = vault
        .rekey(
            Some(&pw(PASSWORD)),
            &pw(PASSWORD),
            Some(Cipher::Cascade),
            &NoFactors,
            ChangeOptions::default(),
            &mut |p| seen.push(p),
        )
        .unwrap();
    assert_ne!(vault.vk.as_slice(), &old_vk[..]);
    assert_eq!(vault.status().cipher, Cipher::Cascade);
    assert!(vault.status().counter > old_counter);
    assert_eq!(values(&vault), before);
    // Progress: every entry once while sealing, then the read-back.
    let sealing: Vec<_> = seen
        .iter()
        .filter(|p| p.phase == Phase::Encrypt)
        .map(|p| (p.done, p.total))
        .collect();
    assert_eq!(sealing, (1..=5).map(|d| (d, 5)).collect::<Vec<_>>());
    assert!(seen.iter().any(|p| p.phase == Phase::Verify && p.done == 5));
    // No record of the old file survives in the new one.
    let (old, new) = (
        format::parse(&old_file, &TEST_POLICY).unwrap(),
        std::fs::read(fx.path()).unwrap(),
    );
    let new = format::parse(&new, &TEST_POLICY).unwrap();
    for record in &new.records {
        assert!(old.records.iter().all(|o| o.sealed != record.sealed));
    }
    assert!(
        !super::vault::suffixed(&fx.path(), ".prev").exists(),
        "the safety copy is removed after the check"
    );
    // The old recovery code is void, the new one works, the password still does.
    drop(vault);
    let by_old = Vault::open(
        fx.env.clone(),
        &fx.path(),
        Credential::Recovery(&code),
        OpenOptions::default(),
    );
    assert_eq!(by_old.err(), Some(Error::Unlock));
    let new_code = report.recovery_code.unwrap();
    let by_new = Vault::open(
        fx.env.clone(),
        &fx.path(),
        Credential::Recovery(&new_code),
        OpenOptions::default(),
    )
    .unwrap();
    assert_eq!(values(&by_new), before);
    assert!(fx.open().is_ok());
}

#[test]
fn rekey_with_an_absent_key_names_the_lock_instead_of_losing_it() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    vault.add_factor_lock(key(1), "blue").unwrap();
    let before = std::fs::read(fx.path()).unwrap();
    let result = vault.rekey(
        Some(&pw(PASSWORD)),
        &pw(PASSWORD),
        None,
        &NoFactors,
        ChangeOptions::default(),
        &mut |_| {},
    );
    assert!(matches!(result, Err(Error::FactorsUnavailable(_))));
    assert_eq!(
        std::fs::read(fx.path()).unwrap(),
        before,
        "nothing was written"
    );
}

// ----- recovery code -------------------------------------------------------------------------

#[test]
fn the_recovery_code_is_grouped_base32_with_a_checksum() {
    let code = RecoveryCode::generate().unwrap();
    let text = code.to_text();
    assert_eq!(text.len(), 56 + 13, "{}", &*text);
    assert!(text.split('-').all(|group| group.len() == 4));
    assert!(text
        .chars()
        .all(|c| c == '-' || c.is_ascii_uppercase() || ('2'..='7').contains(&c)));
    let again = RecoveryCode::parse(&text).unwrap();
    assert_eq!(again.to_text().as_str(), text.as_str());
    // As typed: lower case, blanks, no dashes.
    let typed = text.to_lowercase().replace('-', "  ");
    assert_eq!(
        RecoveryCode::parse(&typed).unwrap().to_text().as_str(),
        text.as_str()
    );
    // A typo is found by the checksum; so are a short code, a foreign character and nonzero padding.
    let mut chars: Vec<char> = text.chars().collect();
    let at = chars.iter().position(|c| *c != '-').unwrap();
    chars[at] = if chars[at] == 'A' { 'B' } else { 'A' };
    assert_eq!(
        RecoveryCode::parse(&chars.iter().collect::<String>()).err(),
        Some(Error::RecoveryCode)
    );
    assert_eq!(
        RecoveryCode::parse(&text[..text.len() - 5]).err(),
        Some(Error::RecoveryCode)
    );
    assert_eq!(
        RecoveryCode::parse("1111-1111").err(),
        Some(Error::RecoveryCode)
    );
    assert_eq!(RecoveryCode::parse("").err(), Some(Error::RecoveryCode));
    // 32 zero bytes: fifty-two A, then the checksum; the checksum is what the format says
    // (the first 20 bits of SHA-512 over the label and the key), so this is a fixed answer.
    let zeros = RecoveryCode::parse(&format!("{}AAAA", "A".repeat(52)));
    assert_eq!(
        zeros.err(),
        Some(Error::RecoveryCode),
        "AAAA is not the checksum of zeros"
    );
}

#[test]
fn the_recovery_code_can_be_checked_and_comes_new_with_a_new_key() {
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(Cipher::XChaCha20Poly1305);
    assert!(vault.verify_recovery(&code));
    assert!(!vault.verify_recovery(&RecoveryCode::generate().unwrap()));
    let recovery_locks = |vault: &Vault| {
        vault
            .status()
            .locks
            .iter()
            .filter(|l| l.kind == LockType::Recovery)
            .map(|l| l.id)
            .collect::<Vec<_>>()
    };
    let rekey = |vault: &mut Vault, recovery: bool| {
        vault
            .rekey(
                Some(&pw(PASSWORD)),
                &pw(PASSWORD),
                None,
                &NoFactors,
                ChangeOptions {
                    recovery,
                    ..ChangeOptions::default()
                },
                &mut |_| {},
            )
            .unwrap()
            .recovery_code
    };
    let fresh = rekey(&mut vault, false).expect("the vault had a recovery lock");
    assert!(!vault.verify_recovery(&code) && vault.verify_recovery(&fresh));
    let old = recovery_locks(&vault);
    assert_eq!(old.len(), 1);
    // Without a recovery lock a new key makes none, unless a new code is asked for.
    vault.remove_lock(&old[0]).unwrap();
    assert!(rekey(&mut vault, false).is_none() && recovery_locks(&vault).is_empty());
    let asked = rekey(&mut vault, true).expect("a new code was asked for");
    assert!(vault.verify_recovery(&asked) && recovery_locks(&vault).len() == 1);
    drop(vault);
    let by_code = |code: &RecoveryCode| {
        Vault::open(
            fx.env.clone(),
            &fx.path(),
            Credential::Recovery(code),
            OpenOptions::default(),
        )
    };
    assert!(by_code(&code).is_err() && by_code(&fresh).is_err());
    let mut vault = by_code(&asked).unwrap();
    // Opened by the code, the vault has no password session: the password opens one, a wrong
    // one does not.
    assert!(vault
        .password_session(Some(&pw("wrong")), &NoFactors)
        .is_err());
    assert!(vault.password_session(None, &NoFactors).is_err());
    vault
        .password_session(Some(&pw(PASSWORD)), &NoFactors)
        .unwrap();
    vault.add_factor_lock(key(1), "blue").unwrap();
}

#[test]
fn the_password_locks_of_a_vault_share_one_key_derivation() {
    let fx = Fixture::new();
    let (vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    let mut slots = vault.slots.clone();
    let (mut header, sealed) = slots[0].clone();
    header.id = [9; 16];
    if let format::SlotKind::Password { salt, .. } = &mut header.kind {
        salt[0] ^= 1;
    }
    slots.push((header, sealed));
    let file = super::image::build(
        &vault.preamble,
        &vault.state,
        &slots,
        &vault.entries,
        &vault.vk,
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(
        format::parse(&file, &TEST_POLICY).err(),
        Some(Error::Corrupt)
    );
}

// ----- backup and restore --------------------------------------------------------------------

#[test]
fn a_backup_is_the_vault_in_its_own_format_with_the_chosen_locks() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(Cipher::Cascade);
    vault.put(name("a"), new_entry("1")).unwrap();
    let recovery_only = vault
        .status()
        .locks
        .iter()
        .find(|l| l.kind == LockType::Recovery)
        .unwrap()
        .id;
    let folder = TempDir::new().0.join("backups");
    let file = vault
        .backup(&folder, &BackupLocks::Only(vec![recovery_only]))
        .unwrap();
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(&folder), 0o700);
    // A folder that exists is left as it is (a USB stick, a shared folder).
    let shared_dir = TempDir::new();
    let shared = shared_dir.0.clone();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
    let kept = vault.backup(&shared, &BackupLocks::All).unwrap();
    assert_eq!(mode(&shared), 0o755);
    assert_eq!(mode(&kept), 0o600);
    let stem = file.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        stem.starts_with("patina-vault-") && stem.ends_with(".pvault"),
        "{stem}"
    );
    // Opens with the recovery code, not with the password (that lock is not in it).
    assert_eq!(
        Vault::check_backup(&fx.env, &file, Credential::Recovery(&code)),
        Ok(1)
    );
    assert_eq!(
        Vault::check_backup(
            &fx.env,
            &file,
            Credential::Password {
                password: &pw(PASSWORD),
                factors: &NoFactors
            }
        )
        .err(),
        Some(Error::Unlock)
    );
    // A second backup in the same second does not overwrite the first.
    let second = vault.backup(&folder, &BackupLocks::All).unwrap();
    assert_ne!(second, file);
    assert_eq!(
        vault
            .backup(&folder, &BackupLocks::Only(vec![[9; 16]]))
            .err(),
        Some(Error::NoSuchLock)
    );
    assert_eq!(
        vault.backup(&folder, &BackupLocks::Only(vec![])).err(),
        Some(Error::LastLock)
    );
    // A damaged or foreign file is no backup.
    let junk = folder.join("junk.pvault");
    std::fs::write(&junk, b"not a vault").unwrap();
    assert_eq!(
        Vault::check_backup(&fx.env, &junk, Credential::Recovery(&code)).err(),
        Some(Error::BackupInvalid)
    );
}

#[test]
fn a_restore_replaces_the_vault_keeps_the_old_file_and_never_lowers_the_counter() {
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("kept"), new_entry("1")).unwrap();
    let folder = TempDir::new().0.join("backups");
    let backup = vault.backup(&folder, &BackupLocks::All).unwrap();
    vault.put(name("later"), new_entry("2")).unwrap();
    let counter = vault.status().counter;
    let vault_id = vault.status().vault_id;
    let current = std::fs::read(fx.path()).unwrap();
    drop(vault);

    let restored = Vault::restore(
        fx.env.clone(),
        &backup,
        &fx.path(),
        Credential::Recovery(&code),
        RestoreOptions::default(),
    )
    .unwrap();
    assert!(restored.get(&name("kept")).is_some() && restored.get(&name("later")).is_none());
    assert!(restored.status().counter > counter, "above everything seen");
    assert!(fx.counters.get(&vault_id).unwrap().unwrap().counter > counter);
    drop(restored);
    // What was replaced is still there, next to it.
    let kept: Vec<_> = std::fs::read_dir(fx.path().parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".vor-restore-"))
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(std::fs::read(kept[0].path()).unwrap(), current);
    // The restored vault opens with the password, and the pre-restore file is now an old copy.
    assert!(fx.open().is_ok());
    std::fs::write(fx.path(), &current).unwrap();
    assert!(matches!(fx.open().err(), Some(Error::Rollback { .. })));
}

#[test]
fn a_restore_refuses_a_weaker_backup_unless_allowed() {
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(Cipher::XChaCha20Poly1305);
    let folder = TempDir::new().0.join("backups");
    let weak_backup = vault.backup(&folder, &BackupLocks::All).unwrap();
    vault
        .change_password(
            Some(&pw(PASSWORD)),
            &pw(PASSWORD),
            STRONGER,
            &NoFactors,
            ChangeOptions::default(),
        )
        .unwrap();
    drop(vault);
    let refused = Vault::restore(
        fx.env.clone(),
        &weak_backup,
        &fx.path(),
        Credential::Recovery(&code),
        RestoreOptions::default(),
    );
    assert_eq!(refused.err(), Some(Error::Downgrade));
    let allowed = Vault::restore(
        fx.env.clone(),
        &weak_backup,
        &fx.path(),
        Credential::Recovery(&code),
        RestoreOptions { allow_weaker: true },
    )
    .unwrap();
    assert_eq!(allowed.status().mark_mem_kib, 64);
}

#[test]
fn a_backup_folder_other_users_can_change_is_told() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let folder = |name: &str, mode: u32| {
        let path = dir.0.join(name);
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    };
    std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    let open = super::backup_folder_open_to_others;
    assert!(!open(&folder("private", 0o700)));
    assert!(!open(&folder("readable", 0o755)));
    assert!(open(&folder("group", 0o770)));
    assert!(open(&folder("everybody", 0o777)));
    assert!(open(&folder("shared-tmp", 0o1777)));
    // A folder that does not exist yet: the folder it will be made in counts.
    assert!(!open(&dir.0.join("private").join("new").join("deeper")));
    assert!(open(&dir.0.join("group").join("new")));
    // A folder of another user (root's, without a sticky bit) is theirs to change.
    // SAFETY: geteuid has no arguments and cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        assert!(open(std::path::Path::new("/")));
    }
}

#[test]
fn without_a_keyring_a_restore_refuses_a_backup_weaker_than_the_vault_it_replaces() {
    let env = Env::new(TEST_POLICY, Arc::new(MemoryCounters::without_keyring()));
    let dir = TempDir::new();
    let path = dir.0.join("secrets").join("vault2");
    let (mut vault, code) = Vault::create(
        env.clone(),
        &path,
        &pw(PASSWORD),
        Cipher::XChaCha20Poly1305,
        SMALL,
        None,
        "",
    )
    .unwrap();
    let weak_backup = vault
        .backup(&dir.0.join("backups"), &BackupLocks::All)
        .unwrap();
    vault
        .change_password(
            Some(&pw(PASSWORD)),
            &pw(PASSWORD),
            STRONGER,
            &NoFactors,
            ChangeOptions::default(),
        )
        .unwrap();
    drop(vault);
    let restore = |options| {
        Vault::restore(
            env.clone(),
            &weak_backup,
            &path,
            Credential::Recovery(&code),
            options,
        )
    };
    assert_eq!(
        restore(RestoreOptions::default()).err(),
        Some(Error::Downgrade)
    );
    assert_eq!(
        restore(RestoreOptions { allow_weaker: true })
            .unwrap()
            .status()
            .mark_mem_kib,
        64
    );
    // A vault of another id in the place says nothing about this one.
    let other = TempDir::new();
    let other_path = other.0.join("vault2");
    drop(
        Vault::create(
            env.clone(),
            &other_path,
            &pw(PASSWORD),
            Cipher::XChaCha20Poly1305,
            STRONGER,
            None,
            "",
        )
        .unwrap(),
    );
    assert!(Vault::restore(
        env.clone(),
        &weak_backup,
        &other_path,
        Credential::Recovery(&code),
        RestoreOptions::default()
    )
    .is_ok());
}

// ----- import of the 3.0 vault ---------------------------------------------------------------

#[test]
fn a_security_key_credential_the_vault_cannot_read_back_is_refused_before_anything_is_written() {
    use super::super::session::testing::fake_key::FakeKey;
    use super::super::vault::test_vault_with_key;
    use crate::modules::secrets::vault::{Credential as FidoCredential, Fido2, FidoError};
    use std::sync::atomic::Ordering;
    /// A key that makes credential ids of 1000 bytes (3.0 took up to 1024).
    struct LongId(FakeKey);
    impl Fido2 for LongId {
        fn make_credential(&self, pin: Option<&Password>) -> Result<FidoCredential, FidoError> {
            let mut credential = self.0.make_credential(pin)?;
            credential.id.resize(1000, self.0.device);
            Ok(credential)
        }
        fn hmac_secret(
            &self,
            credential: &FidoCredential,
            salt: &[u8; 32],
        ) -> Result<super::super::vault::LockedBytes, FidoError> {
            self.0.hmac_secret(credential, salt)
        }
        fn touch(&self, credential: &FidoCredential) -> Result<(), FidoError> {
            self.0.touch(credential)
        }
    }
    let dir = TempDir::new();
    let old_path = dir.0.join("secrets").join("vault");
    let key = LongId(FakeKey::new(7));
    drop(test_vault_with_key(&old_path, &key));
    let touches = key.0.touches.load(Ordering::SeqCst);
    let names = || {
        let mut names: Vec<_> = std::fs::read_dir(old_path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let before = names();
    let new_path = dir.0.join("secrets").join("vault2");
    let result = migrate_legacy(
        env().0,
        &old_path,
        &new_path,
        &pw("correct horse battery"),
        &key,
        (Cipher::XChaCha20Poly1305, SMALL),
        &mut |_| {},
    );
    assert_eq!(result.err(), Some(Error::FactorTooLong));
    // Nothing written, no copy made, the key not asked.
    assert_eq!(names(), before);
    assert_eq!(key.0.touches.load(Ordering::SeqCst), touches);
    // A lock with a descriptor longer than a lock holds (or none): refused when the vault is
    // made and when a lock is added.
    let too_long = |descriptor: Vec<u8>, kind| NewFactor {
        reference: FactorRef { kind, descriptor },
        secret: FactorSecret::new(&[1; 32]),
    };
    let fx = Fixture::new();
    for factor in [
        too_long(vec![1; format::MAX_DESCRIPTOR + 1], FactorKind::KeyFile),
        too_long(Vec::new(), FactorKind::Fido2HmacSecret),
    ] {
        let made = Vault::create(
            fx.env.clone(),
            &fx.path(),
            &pw(PASSWORD),
            Cipher::XChaCha20Poly1305,
            SMALL,
            Some(factor),
            "",
        );
        assert_eq!(made.err(), Some(Error::FactorTooLong));
        assert!(!fx.path().exists());
    }
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    assert_eq!(
        vault
            .add_factor_lock(
                too_long(
                    vec![1; format::MAX_DESCRIPTOR + 1],
                    FactorKind::Fido2HmacSecret
                ),
                "",
            )
            .err(),
        Some(Error::FactorTooLong)
    );
    assert_eq!(vault.status().locks.len(), 2);
}

#[test]
fn the_import_of_a_vault_with_a_security_key_needs_the_same_key_afterwards() {
    use super::super::session::factors::Factors;
    use super::super::session::testing::fake_key::FakeKey;
    use super::super::vault::test_vault_with_key;
    let dir = TempDir::new();
    let old_path = dir.0.join("secrets").join("vault");
    let key = FakeKey::new(7);
    let mut old = test_vault_with_key(&old_path, &key);
    old.put(name("db-prod"), new_entry("pw-1")).unwrap();
    drop(old);
    assert!(inspect_legacy(&old_path).unwrap().security_key);
    let (env, _) = env();
    let new_path = dir.0.join("secrets").join("vault2");
    // Without the key there is no import at all.
    assert!(migrate_legacy(
        env.clone(),
        &old_path,
        &new_path,
        &pw("correct horse battery"),
        &NoFido,
        (Cipher::XChaCha20Poly1305, SMALL),
        &mut |_| {},
    )
    .is_err());
    assert!(!new_path.exists());
    let migrated = migrate_legacy(
        env.clone(),
        &old_path,
        &new_path,
        &pw("correct horse battery"),
        &key,
        (Cipher::XChaCha20Poly1305, SMALL),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        migrated.vault.status().locks[0].kind,
        LockType::PasswordWithFactor(FactorKind::Fido2HmacSecret)
    );
    drop(migrated);
    let open = |fido: &dyn crate::modules::secrets::vault::Fido2| {
        Vault::open(
            env.clone(),
            &new_path,
            Credential::Password {
                password: &pw("correct horse battery"),
                factors: &Factors {
                    fido,
                    key_file: None,
                },
            },
            OpenOptions::default(),
        )
    };
    assert!(open(&NoFido).is_err(), "the password alone opens nothing");
    assert!(open(&FakeKey::new(8)).is_err(), "another key neither");
    assert_eq!(values(&open(&key).unwrap()).len(), 1);
}

#[test]
fn the_import_keeps_a_copy_checks_every_entry_and_leaves_the_old_vault_alone() {
    use super::super::vault::test_vault;
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let old_path = dir.0.join("secrets").join("vault");
    let mut old = test_vault(&old_path);
    old.put(name("db-prod"), new_entry("pw-1")).unwrap();
    old.put(name("api.token"), new_entry("tok")).unwrap();
    drop(old);
    let old_bytes = std::fs::read(&old_path).unwrap();
    let info = inspect_legacy(&old_path).unwrap();
    assert!(!info.security_key && info.size == old_bytes.len() as u64);
    // A vault of format 2 is no legacy vault, and a missing file is none either.
    let (env, _) = env();
    let new_path = dir.0.join("secrets").join("vault2");
    assert_eq!(
        inspect_legacy(&dir.0.join("nope")).err(),
        Some(Error::NoVault)
    );

    let wrong = migrate_legacy(
        env.clone(),
        &old_path,
        &new_path,
        &pw("wrong password"),
        &NoFido,
        (Cipher::XChaCha20Poly1305, SMALL),
        &mut |_| {},
    );
    assert_eq!(wrong.err(), Some(Error::Unlock));
    assert!(!new_path.exists());

    let mut steps = Vec::new();
    let migrated = migrate_legacy(
        env.clone(),
        &old_path,
        &new_path,
        &pw("correct horse battery"),
        &NoFido,
        (Cipher::Cascade, SMALL),
        &mut |p| steps.push((p.done, p.total)),
    )
    .unwrap();
    assert_eq!(steps.last(), Some(&(2, 2)));
    assert_eq!(values(&migrated.vault).len(), 2);
    assert_eq!(
        std::fs::read(&old_path).unwrap(),
        old_bytes,
        "the old vault is untouched"
    );
    assert_eq!(std::fs::read(&migrated.backup).unwrap(), old_bytes);
    assert_eq!(
        std::fs::metadata(&migrated.backup)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert!(migrated.backup.to_string_lossy().ends_with(".vor-3.1"));
    // Times and every field came along; the new vault opens from disk.
    let opened = Vault::open(
        env.clone(),
        &new_path,
        Credential::Password {
            password: &pw("correct horse battery"),
            factors: &NoFactors,
        },
        OpenOptions::default(),
    )
    .unwrap();
    let e: &Entry = opened.get(&name("db-prod")).unwrap();
    assert_eq!(
        (e.value().as_bytes(), e.user(), e.approval()),
        (&b"pw-1"[..], Some("admin"), Approval::Confirm)
    );
    assert!(migrated.vault.verify_recovery(&migrated.recovery_code));
    // A second import to the same place is refused; the copy is not overwritten.
    drop((opened, migrated));
    let again = migrate_legacy(
        env.clone(),
        &old_path,
        &new_path,
        &pw("correct horse battery"),
        &NoFido,
        (Cipher::Cascade, SMALL),
        &mut |_| {},
    );
    assert_eq!(again.err(), Some(Error::Exists));
    assert_eq!(inspect_legacy(&new_path).err(), Some(Error::NotLegacy));
}

// ----- process hardening ---------------------------------------------------------------------

#[test]
fn the_process_has_no_core_dumps_once_a_vault_is_used() {
    let fx = Fixture::new();
    let (vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    let status = vault.status();
    assert!(status.hardening.dumpable_off && status.hardening.core_limit_zero);
    // SAFETY: plain integer calls and a struct valid for the call.
    unsafe {
        assert_eq!(libc::prctl(libc::PR_GET_DUMPABLE), 0);
        let mut limit = libc::rlimit {
            rlim_cur: 1,
            rlim_max: 1,
        };
        libc::getrlimit(libc::RLIMIT_CORE, &mut limit);
        assert_eq!(limit.rlim_cur, 0);
    }
    // The vault key is locked where the limit allows (a tiny buffer fits any limit but 0).
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes into the struct.
    unsafe { libc::getrlimit(libc::RLIMIT_MEMLOCK, &mut limit) };
    if limit.rlim_cur >= 1 << 20 {
        assert_eq!(status.memory_lock, super::vault::MemoryLock::Locked);
    }
}

// ----- texts ---------------------------------------------------------------------------------

#[test]
fn errors_have_texts_and_name_no_secret() {
    for error in [
        Error::NoVault,
        Error::Unlock,
        Error::Corrupt,
        Error::Params,
        Error::Downgrade,
        Error::Rollback {
            file: 1,
            keyring: 2,
        },
        Error::Memory {
            needed_mib: 1,
            available_mib: None,
        },
        Error::PasswordTooShort,
        Error::RecoveryCode,
        Error::Factor(FactorError::Refused),
        Error::FactorsUnavailable(vec![[0; 16]]),
        Error::BackupInvalid,
        Error::NotLegacy,
    ] {
        assert!(!error.to_string().is_empty());
    }
}

// ----- fuzz seeds ----------------------------------------------------------------------------

fn seed_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/corpus/vault2")
}

/// Writes the seeds of the fuzz target `vault2` (run once, by hand):
/// `PATINA_WRITE_SEEDS=1 cargo test --bin patina write_the_fuzz_seeds -- --ignored`.
#[test]
#[ignore = "writes files into fuzz/corpus/vault2; run by hand"]
fn write_the_fuzz_seeds() {
    assert!(std::env::var_os("PATINA_WRITE_SEEDS").is_some());
    let dir = seed_dir();
    for cipher in Cipher::ALL {
        let fx = Fixture::new();
        let (mut vault, _) = fx.create(cipher);
        vault
            .put(name("db-prod"), new_entry("first value"))
            .unwrap();
        vault
            .put(name("api.token"), new_entry("second value"))
            .unwrap();
        vault.add_factor_lock(key(1), "blue key").unwrap();
        let vk = vault.vk.as_slice().to_vec();
        let file = std::fs::read(fx.path()).unwrap();
        let word = format!("{cipher:?}").to_lowercase();
        let with_key = |bytes: &[u8]| [&[0u8][..], &vk, bytes].concat();
        std::fs::write(dir.join(format!("file-{word}-seed")), with_key(&file)).unwrap();
        if cipher == Cipher::XChaCha20Poly1305 {
            std::fs::write(dir.join("file-cut-seed"), with_key(&file[..file.len() / 2])).unwrap();
            std::fs::write(
                dir.join("file-padded-seed"),
                with_key(&[&file[..], &[0u8; 8]].concat()),
            )
            .unwrap();
            // The header asks for more than the ceiling (memory field of the first lock).
            let mut hostile = file.clone();
            let parsed = format::parse(&file, &TEST_POLICY).unwrap();
            let at =
                parsed.slots[0].header_bytes.as_ptr() as usize - file.as_ptr() as usize + 26 + 1;
            hostile[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
            std::fs::write(dir.join("file-hostile-memory-seed"), with_key(&hostile)).unwrap();
            let entry = vault
                .entries()
                .next()
                .map(|(n, e)| super::entry::encode(n, e).unwrap())
                .unwrap();
            std::fs::write(
                dir.join("entry-seed"),
                [&[1u8][..], entry.as_slice()].concat(),
            )
            .unwrap();
        }
    }
}

#[test]
fn the_committed_fuzz_seeds_are_real_vaults() {
    let mut opened = 0;
    for entry in std::fs::read_dir(seed_dir()).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        if let Some(rest) = name
            .strip_prefix("file-")
            .filter(|_| bytes.first() == Some(&0))
        {
            let (key, file) = bytes[1..].split_at(32);
            let parsed = format::parse(file, &TEST_POLICY);
            let vk = crate::modules::secrets::vault::LockedBytes::from_slice(key);
            match rest {
                r if r.starts_with("hostile") => {
                    assert_eq!(parsed.err(), Some(Error::Params), "{name}")
                }
                r if r.starts_with("cut") || r.starts_with("padded") => {
                    assert!(parsed.is_err(), "{name}")
                }
                _ => {
                    assert_eq!(
                        super::image::open_records(&parsed.unwrap(), &vk).map(|e| e.len()),
                        Ok(2),
                        "{name}"
                    );
                    opened += 1;
                }
            }
        } else if name == "entry-seed" {
            assert!(super::entry::decode(&bytes[1..]).is_some());
        }
    }
    assert_eq!(opened, 3, "one file seed per cipher");
}

// ----- nothing is ever written over a file that is there ------------------------------------

/// Every kind of thing that can sit at a vault path, as bytes in a file or as another kind of
/// entry; each is made at `path`.
fn plant(kind: &str, path: &std::path::Path, valid: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    match kind {
        "valid" => std::fs::write(path, valid).unwrap(),
        "garbage" => std::fs::write(path, b"this was never a vault, but it is somebody's").unwrap(),
        "empty" => std::fs::write(path, b"").unwrap(),
        "truncated" => std::fs::write(path, &valid[..valid.len() / 2]).unwrap(),
        "header" => std::fs::write(path, &valid[..9]).unwrap(),
        "folder" => std::fs::create_dir(path).unwrap(),
        "dangling-link" => {
            std::os::unix::fs::symlink(path.with_file_name("nowhere"), path).unwrap()
        }
        "link" => {
            let target = path.with_file_name("target");
            std::fs::write(&target, valid).unwrap();
            std::os::unix::fs::symlink(&target, path).unwrap();
        }
        other => panic!("{other}"),
    }
}

/// What is at `path`, to see that it did not change.
fn snapshot(path: &std::path::Path) -> (Option<Vec<u8>>, Option<std::path::PathBuf>, bool) {
    let meta = std::fs::symlink_metadata(path).unwrap();
    (
        meta.is_file().then(|| std::fs::read(path).unwrap()),
        std::fs::read_link(path).ok(),
        meta.is_dir(),
    )
}

const PLANTED: [&str; 8] = [
    "valid",
    "garbage",
    "empty",
    "truncated",
    "header",
    "folder",
    "dangling-link",
    "link",
];

#[test]
fn creating_a_vault_never_replaces_whatever_is_at_its_path() {
    for kind in PLANTED {
        let fx = Fixture::new();
        let valid = {
            let other = Fixture::new();
            drop(other.create(Cipher::XChaCha20Poly1305));
            std::fs::read(other.path()).unwrap()
        };
        plant(kind, &fx.path(), &valid);
        let before = snapshot(&fx.path());
        let made = Vault::create(
            fx.env.clone(),
            &fx.path(),
            &pw(PASSWORD),
            Cipher::XChaCha20Poly1305,
            SMALL,
            None,
            "",
        );
        assert_eq!(made.err(), Some(Error::Exists), "{kind}");
        assert_eq!(snapshot(&fx.path()), before, "{kind}: untouched");
    }
}

/// Puts a file at `path` the moment the vault asks the keyring: after the checks, just before
/// the write (a race the file system alone decides).
struct Appearing {
    path: std::path::PathBuf,
    bytes: Vec<u8>,
    inner: MemoryCounters,
}

impl CounterStore for Appearing {
    fn get(&self, id: &super::Id) -> Result<Option<super::Mark>, super::CounterError> {
        let _ = std::fs::write(&self.path, &self.bytes);
        self.inner.get(id)
    }
    fn set(&self, id: &super::Id, mark: super::Mark) -> Result<(), super::CounterError> {
        self.inner.set(id, mark)
    }
}

fn appearing(path: &std::path::Path, bytes: &[u8]) -> Env {
    Env::new(
        TEST_POLICY,
        Arc::new(Appearing {
            path: path.to_owned(),
            bytes: bytes.to_vec(),
            inner: MemoryCounters::default(),
        }),
    )
}

#[test]
fn a_file_that_appears_while_the_vault_is_made_stays_and_the_creation_fails() {
    let fx = Fixture::new();
    let planted = b"somebody else's vault, written a moment ago";
    let made = Vault::create(
        appearing(&fx.path(), planted),
        &fx.path(),
        &pw(PASSWORD),
        Cipher::XChaCha20Poly1305,
        SMALL,
        None,
        "",
    );
    assert_eq!(made.err(), Some(Error::Exists));
    assert_eq!(std::fs::read(fx.path()).unwrap(), planted);
    // Nothing of ours is left next to it.
    let names: Vec<_> = std::fs::read_dir(fx.path().parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(names.is_empty(), "{names:?}");
}

#[test]
fn the_write_of_a_new_file_takes_the_name_or_fails_and_never_replaces() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let path = dir.0.join("sub").join("file");
    super::store::write_file_new(&path, b"first").unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(
        super::store::write_file_new(&path, b"second").err(),
        Some(Error::Exists)
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    // A link, also a dangling one, is a name that is taken.
    let link = dir.0.join("sub").join("link");
    std::os::unix::fs::symlink(dir.0.join("nowhere"), &link).unwrap();
    assert_eq!(
        super::store::write_file_new(&link, b"x").err(),
        Some(Error::Exists)
    );
    assert!(!dir.0.join("nowhere").exists());
    // The same for the file in a folder the user chose (a backup).
    assert_eq!(
        super::store::write_file_in_folder(&path, b"third").err(),
        Some(Error::Exists)
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
}

#[test]
fn a_backup_never_removes_the_temporary_file_of_another_writer() {
    let dir = TempDir::new();
    let path = dir.0.join("patina-vault-20270101-000000.pvault");
    // Another Patina writes this very backup right now: its temporary file is there.
    let theirs = dir.0.join(".patina-vault-20270101-000000.pvault.tmp");
    std::fs::write(&theirs, b"half written by the other one").unwrap();
    assert_eq!(
        super::store::write_file_in_folder(&path, b"mine").err(),
        Some(Error::Exists)
    );
    assert_eq!(
        std::fs::read(&theirs).unwrap(),
        b"half written by the other one"
    );
    assert!(!path.exists());
    // Without a foreign file the write works and leaves nothing behind.
    std::fs::remove_file(&theirs).unwrap();
    super::store::write_file_in_folder(&path, b"mine").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");
    assert!(!theirs.exists());
}

#[test]
fn a_copy_takes_the_first_free_name_and_never_replaces_one() {
    let dir = TempDir::new();
    let base = dir.0.join("vault.vor-3.1");
    let kept = |bytes: &[u8], reuse| super::store::keep_copy(&base, bytes, reuse).unwrap();
    assert_eq!(kept(b"one", false), base);
    // Taken: the next name, the first stays.
    let second = kept(b"two", false);
    assert_eq!(second, dir.0.join("vault.vor-3.1.1"));
    assert_eq!(std::fs::read(&base).unwrap(), b"one");
    // The same bytes again: another name without `reuse`, the existing copy with it.
    assert_eq!(kept(b"two", true), second);
    assert_eq!(kept(b"two", false), dir.0.join("vault.vor-3.1.2"));
    // A link is a taken name, not a copy.
    std::os::unix::fs::symlink(dir.0.join("nowhere"), dir.0.join("vault.vor-3.1.3")).unwrap();
    assert_eq!(kept(b"two", true), second);
    assert_eq!(kept(b"three", true), dir.0.join("vault.vor-3.1.4"));
    assert!(!dir.0.join("nowhere").exists());
}

#[test]
fn the_import_copy_keeps_a_copy_that_is_there_under_its_name_and_takes_another() {
    use super::super::vault::test_vault;
    let dir = TempDir::new();
    let old_path = dir.0.join("secrets").join("vault");
    let mut old = test_vault(&old_path);
    old.put(name("db-prod"), new_entry("pw-1")).unwrap();
    drop(old);
    let taken = dir.0.join("secrets").join("vault.vor-3.1");
    std::fs::write(&taken, b"an older, different copy").unwrap();
    let dangling = dir.0.join("secrets").join("vault.vor-3.1.1");
    std::os::unix::fs::symlink(dir.0.join("nowhere"), &dangling).unwrap();
    let (env, _) = env();
    let new_path = dir.0.join("secrets").join("vault2");
    let migrated = migrate_legacy(
        env,
        &old_path,
        &new_path,
        &pw("correct horse battery"),
        &NoFido,
        (Cipher::XChaCha20Poly1305, SMALL),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        migrated.backup,
        dir.0.join("secrets").join("vault.vor-3.1.2")
    );
    assert_eq!(
        std::fs::read(&migrated.backup).unwrap(),
        std::fs::read(&old_path).unwrap()
    );
    assert_eq!(std::fs::read(&taken).unwrap(), b"an older, different copy");
    assert!(std::fs::symlink_metadata(&dangling).unwrap().is_symlink());
}

#[test]
fn an_import_onto_a_file_that_is_there_or_appears_leaves_that_file_alone() {
    use super::super::vault::test_vault;
    for kind in PLANTED {
        let dir = TempDir::new();
        let old_path = dir.0.join("secrets").join("vault");
        let mut old = test_vault(&old_path);
        old.put(name("db-prod"), new_entry("pw-1")).unwrap();
        drop(old);
        let old_bytes = std::fs::read(&old_path).unwrap();
        let new_path = dir.0.join("secrets").join("vault2");
        plant(kind, &new_path, &old_bytes);
        let before = snapshot(&new_path);
        let (env, _) = env();
        let result = migrate_legacy(
            env,
            &old_path,
            &new_path,
            &pw("correct horse battery"),
            &NoFido,
            (Cipher::XChaCha20Poly1305, SMALL),
            &mut |_| {},
        );
        assert_eq!(result.err(), Some(Error::Exists), "{kind}");
        assert_eq!(snapshot(&new_path), before, "{kind}");
        assert_eq!(std::fs::read(&old_path).unwrap(), old_bytes);
    }
    // A file that comes after the checks is not removed by the clean-up of a failed import.
    let dir = TempDir::new();
    let old_path = dir.0.join("secrets").join("vault");
    drop(test_vault(&old_path));
    let new_path = dir.0.join("secrets").join("vault2");
    let planted = b"a vault that appeared meanwhile";
    let result = migrate_legacy(
        appearing(&new_path, planted),
        &old_path,
        &new_path,
        &pw("correct horse battery"),
        &NoFido,
        (Cipher::XChaCha20Poly1305, SMALL),
        &mut |_| {},
    );
    assert_eq!(result.err(), Some(Error::Exists));
    assert_eq!(std::fs::read(&new_path).unwrap(), planted);
}

#[test]
fn backups_in_one_second_all_stay_and_a_name_that_is_taken_is_skipped() {
    let fx = Fixture::new();
    let (vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    let folder = TempDir::new().0.join("backups");
    let paths: Vec<_> = (0..4)
        .map(|_| vault.backup(&folder, &BackupLocks::All).unwrap())
        .collect();
    let mut sorted = paths.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 4, "{paths:?}");
    // A file with the name of the next backup is not replaced, whatever the second.
    let taken = std::fs::read_dir(&folder).unwrap().count();
    for path in &paths {
        std::fs::write(path, b"overwritten by the test, not by the vault").unwrap();
    }
    let fifth = vault.backup(&folder, &BackupLocks::All).unwrap();
    assert!(!paths.contains(&fifth));
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), taken + 1);
    for path in &paths {
        assert_eq!(
            std::fs::read(path).unwrap(),
            b"overwritten by the test, not by the vault"
        );
    }
}

#[test]
fn two_restores_in_one_second_keep_both_replaced_files() {
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("kept"), new_entry("1")).unwrap();
    let folder = TempDir::new().0.join("backups");
    let backup = vault.backup(&folder, &BackupLocks::All).unwrap();
    vault.put(name("later"), new_entry("2")).unwrap();
    drop(vault);
    let first_old = std::fs::read(fx.path()).unwrap();
    let restore = || {
        Vault::restore(
            fx.env.clone(),
            &backup,
            &fx.path(),
            Credential::Recovery(&code),
            RestoreOptions::default(),
        )
        .unwrap()
    };
    drop(restore());
    let second_old = std::fs::read(fx.path()).unwrap();
    drop(restore());
    let kept: Vec<Vec<u8>> = std::fs::read_dir(fx.path().parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".vor-restore-"))
        .map(|e| std::fs::read(e.path()).unwrap())
        .collect();
    assert_eq!(kept.len(), 2);
    assert!(kept.contains(&first_old) && kept.contains(&second_old));
}

#[test]
fn a_restore_over_a_damaged_file_keeps_it_and_over_a_folder_changes_nothing() {
    let fx = Fixture::new();
    let (mut vault, code) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("kept"), new_entry("1")).unwrap();
    let folder = TempDir::new().0.join("backups");
    let backup = vault.backup(&folder, &BackupLocks::All).unwrap();
    drop(vault);
    let damaged = {
        let mut bytes = std::fs::read(fx.path()).unwrap();
        bytes.truncate(bytes.len() / 2);
        bytes
    };
    std::fs::write(fx.path(), &damaged).unwrap();
    let restored = Vault::restore(
        fx.env.clone(),
        &backup,
        &fx.path(),
        Credential::Recovery(&code),
        RestoreOptions::default(),
    )
    .unwrap();
    assert!(restored.get(&name("kept")).is_some());
    let copies: Vec<Vec<u8>> = std::fs::read_dir(fx.path().parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".vor-restore-"))
        .map(|e| std::fs::read(e.path()).unwrap())
        .collect();
    assert_eq!(copies, vec![damaged]);
    drop(restored);
    // A folder in the place of the vault: refused, and still a folder.
    let other = Fixture::new();
    std::fs::create_dir_all(other.path()).unwrap();
    let result = Vault::restore(
        other.env.clone(),
        &backup,
        &other.path(),
        Credential::Recovery(&code),
        RestoreOptions::default(),
    );
    assert!(result.is_err());
    assert!(other.path().is_dir());
}

#[test]
fn a_rekey_never_replaces_an_older_prev_file() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("a"), new_entry("1")).unwrap();
    let prev = super::vault::suffixed(&fx.path(), ".prev");
    std::fs::write(&prev, b"the last copy of an earlier, unfinished rekey").unwrap();
    vault
        .rekey(
            Some(&pw(PASSWORD)),
            &pw(PASSWORD),
            None,
            &NoFactors,
            ChangeOptions::default(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        std::fs::read(&prev).unwrap(),
        b"the last copy of an earlier, unfinished rekey"
    );
    assert!(!super::vault::suffixed(&fx.path(), ".prev.1").exists());
    assert!(fx.open().is_ok());
}

#[test]
fn only_a_file_that_reads_and_parses_counts_as_a_vault() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let valid = {
        let fx = Fixture::new();
        drop(fx.create(Cipher::XChaCha20Poly1305));
        std::fs::read(fx.path()).unwrap()
    };
    for (kind, readable) in [
        ("valid", true),
        ("garbage", false),
        ("empty", false),
        ("truncated", false),
        ("header", false),
        ("folder", false),
        ("dangling-link", false),
        ("link", false),
    ] {
        let path = dir.0.join(kind).join("vault2");
        plant(kind, &path, &valid);
        assert_eq!(super::is_readable_vault(&path), readable, "{kind}");
    }
    // A damaged middle (a vault of another version in the header) is not a vault either.
    let mut bumped = valid.clone();
    bumped[8] = 0xFF;
    let path = dir.0.join("version");
    std::fs::write(&path, &bumped).unwrap();
    assert!(!super::is_readable_vault(&path));
    // No right to read.
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        let path = dir.0.join("closed");
        std::fs::write(&path, &valid).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o0)).unwrap();
        assert!(!super::is_readable_vault(&path));
    }
}

#[test]
fn a_failed_import_never_removes_a_file_that_is_not_its_own() {
    use super::super::session::testing::fake_key::FakeKey;
    use super::super::vault::test_vault_with_key;
    use crate::modules::secrets::vault::{Credential as FidoCredential, Fido2, FidoError};
    /// A key that, when asked, makes another process put a file where the import will write.
    struct Racing<'a>(FakeKey, &'a std::path::Path);
    impl Fido2 for Racing<'_> {
        fn make_credential(&self, pin: Option<&Password>) -> Result<FidoCredential, FidoError> {
            self.0.make_credential(pin)
        }
        fn hmac_secret(
            &self,
            credential: &FidoCredential,
            salt: &[u8; 32],
        ) -> Result<super::super::vault::LockedBytes, FidoError> {
            std::fs::write(self.1, b"another process wrote this").unwrap();
            self.0.hmac_secret(credential, salt)
        }
        fn touch(&self, credential: &FidoCredential) -> Result<(), FidoError> {
            self.0.touch(credential)
        }
    }
    let dir = TempDir::new();
    let old_path = dir.0.join("secrets").join("vault");
    let key = FakeKey::new(7);
    let mut old = test_vault_with_key(&old_path, &key);
    old.put(name("db-prod"), new_entry("pw-1")).unwrap();
    drop(old);
    let (env, _) = env();
    let new_path = dir.0.join("secrets").join("vault2");
    let result = migrate_legacy(
        env,
        &old_path,
        &new_path,
        &pw("correct horse battery"),
        &Racing(key, &new_path),
        (Cipher::XChaCha20Poly1305, SMALL),
        &mut |_| {},
    );
    assert_eq!(result.err(), Some(Error::Exists));
    assert_eq!(
        std::fs::read(&new_path).unwrap(),
        b"another process wrote this",
        "the foreign file stays"
    );
}

#[test]
fn a_rekey_says_when_the_copy_of_the_old_vault_could_not_be_removed() {
    use std::os::unix::fs::PermissionsExt;
    // A folder that cannot be changed does not stop root.
    // SAFETY: geteuid has no arguments and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("a"), new_entry("1")).unwrap();
    let folder = fx.path().parent().unwrap().to_owned();
    let report = vault.rekey(
        Some(&pw(PASSWORD)),
        &pw(PASSWORD),
        None,
        &NoFactors,
        ChangeOptions::default(),
        // The read-back is done: from here nothing but the removal touches the folder.
        &mut |p| {
            if p.phase == Phase::Verify && p.done == p.total {
                std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
            }
        },
    );
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let report = report.unwrap();
    assert!(report.old_copy_left);
    assert!(super::vault::suffixed(&fx.path(), ".prev").exists());
    // Normally it is gone and nothing is said.
    let report = vault
        .rekey(
            Some(&pw(PASSWORD)),
            &pw(PASSWORD),
            None,
            &NoFactors,
            ChangeOptions::default(),
            &mut |_| {},
        )
        .unwrap();
    assert!(!report.old_copy_left);
}

fn rekey_plain(vault: &mut Vault) -> Result<super::RekeyReport, Error> {
    vault.rekey(
        Some(&pw(PASSWORD)),
        &pw(PASSWORD),
        None,
        &NoFactors,
        ChangeOptions::default(),
        &mut |_| {},
    )
}

fn prev_names(fx: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fx.path().parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".prev"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_rekey_that_fails_leaves_no_copy_of_the_vault_with_the_old_key() {
    let fx = Fixture::new();
    let (mut first, _) = fx.create(Cipher::XChaCha20Poly1305);
    first.put(name("a"), new_entry("1")).unwrap();
    let mut second = fx.open().unwrap();
    second.put(name("b"), new_entry("2")).unwrap();
    // `first` is behind the file now: its rekey is refused, and must not keep a copy.
    assert_eq!(rekey_plain(&mut first).err(), Some(Error::ChangedElsewhere));
    assert_eq!(prev_names(&fx), Vec::<String>::new());
    assert!(fx.open().unwrap().get(&name("b")).is_some());
}

#[test]
fn a_rekey_that_works_removes_what_unfinished_ones_left_of_this_vault_only() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("a"), new_entry("1")).unwrap();
    let old = std::fs::read(fx.path()).unwrap();
    let other = Fixture::new();
    let (foreign, _) = other.create(Cipher::XChaCha20Poly1305);
    drop(foreign);
    let foreign = std::fs::read(other.path()).unwrap();
    let prev = |suffix: &str| super::vault::suffixed(&fx.path(), suffix);
    // Three copies of this vault from rekeys that did not finish, a vault of another id, a
    // file that is no vault at all.
    std::fs::write(prev(".prev"), &old).unwrap();
    std::fs::write(prev(".prev.1"), &old).unwrap();
    std::fs::write(prev(".prev.2"), &foreign).unwrap();
    std::fs::write(prev(".prev.3"), b"notes of the user").unwrap();
    let report = rekey_plain(&mut vault).unwrap();
    assert!(!report.old_copy_left);
    assert_eq!(prev_names(&fx), ["vault2.prev.2", "vault2.prev.3"]);
    assert_eq!(std::fs::read(prev(".prev.2")).unwrap(), foreign);
    assert_eq!(
        std::fs::read(prev(".prev.3")).unwrap(),
        b"notes of the user"
    );
}

#[test]
fn rekeys_that_crashed_in_a_row_do_not_pile_up_copies_or_block_the_next() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    let prev = |n: usize| {
        let suffix = if n == 0 {
            ".prev".to_owned()
        } else {
            format!(".prev.{n}")
        };
        super::vault::suffixed(&fx.path(), &suffix)
    };
    // 99 rekeys that crashed after their write (each left a copy of an older state) and one
    // that crashed before it (a copy with the bytes of the vault): every name is taken.
    for n in 0..99 {
        vault.put(name("a"), new_entry(&n.to_string())).unwrap();
        std::fs::copy(fx.path(), prev(n)).unwrap();
    }
    vault.put(name("a"), new_entry("last")).unwrap();
    std::fs::copy(fx.path(), prev(99)).unwrap();
    std::fs::write(prev(42), b"notes of the user").unwrap();
    let report = rekey_plain(&mut vault).unwrap();
    assert!(!report.old_copy_left);
    assert_eq!(prev_names(&fx), ["vault2.prev.42"]);
    assert_eq!(std::fs::read(prev(42)).unwrap(), b"notes of the user");
    let again = fx.open().unwrap();
    assert_eq!(again.get(&name("a")).unwrap().value.as_bytes(), b"last");
}

#[test]
fn a_rekey_says_when_the_keepass_keys_stay_sealed_under_the_old_key() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("a"), new_entry("1")).unwrap();
    vault
        .update_kdbx_keys(|keys| {
            keys.insert(
                "kdbx:0123456789abcdef".to_owned(),
                zeroize::Zeroizing::new([7u8; 32]),
            );
        })
        .unwrap();
    let path = fx.path();
    let held = std::cell::RefCell::new(None);
    let report = vault.rekey(
        Some(&pw(PASSWORD)),
        &pw(PASSWORD),
        None,
        &NoFactors,
        ChangeOptions::default(),
        // The read-back is done: another Patina holds the writer lock of the vault now, so the
        // keys cannot be sealed again.
        &mut |p| {
            if p.phase == Phase::Verify && p.done == p.total {
                *held.borrow_mut() = Some(super::store::writer_lock(&path).unwrap());
            }
        },
    );
    drop(held);
    let report = report.unwrap();
    assert!(report.keys_not_moved);
    // The file sealed under the void key is gone, not left for whoever has that key.
    assert!(!super::vault::suffixed(&fx.path(), ".kdbx-keys").exists());
    // Nothing else is said: the copy of the old vault went.
    assert!(!report.old_copy_left);
    // No file, no keys, and nothing to move at the next rekey.
    assert_eq!(vault.kdbx_keys().map(|keys| keys.len()), Ok(0));
    assert!(!rekey_plain(&mut vault).unwrap().keys_not_moved);
}

#[test]
fn a_secret_renamed_to_another_case_is_replaced_in_one_write() {
    let fx = Fixture::new();
    let (mut vault, _) = fx.create(Cipher::XChaCha20Poly1305);
    vault.put(name("Db-Pass"), new_entry("1")).unwrap();
    vault.put(name("other"), new_entry("2")).unwrap();
    let created = vault.get(&name("Db-Pass")).unwrap().created;
    let before = vault.status().counter;
    vault
        .put_renamed(&name("Db-Pass"), name("db-pass"), new_entry("3"))
        .unwrap();
    // One write: a cut between two of them (or a full disk for the second) cannot lose it.
    assert_eq!(vault.status().counter, before + 1);
    assert!(vault.get(&name("Db-Pass")).is_none());
    assert_eq!(vault.get(&name("db-pass")).unwrap().created, created);
    // Refused without a write: a name of another secret, a secret that is not there.
    assert_eq!(
        vault
            .put_renamed(&name("db-pass"), name("OTHER"), new_entry("4"))
            .err(),
        Some(Error::NameTaken)
    );
    assert_eq!(
        vault
            .put_renamed(&name("nothing"), name("x"), new_entry("4"))
            .err(),
        Some(Error::NoVault)
    );
    assert_eq!(vault.status().counter, before + 1);
    let again = fx.open().unwrap();
    assert_eq!(again.len(), 2);
    assert!(again.get(&name("db-pass")).is_some());
}
