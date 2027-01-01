// SPDX-License-Identifier: GPL-3.0-or-later
//! The key file of the KeePass files that unlock with the vault: its format, what it is bound
//! to, the move of the keys an earlier development build kept inside the vault, and (the
//! reason for the file) that a vault and its backups written with the feature on hold nothing a
//! Patina 3.1 does not know.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use zeroize::Zeroizing;

use super::super::super::vault::{
    Approval, Entry, LockedBytes, NewEntry, Password, SecretName, SecretValue,
};
use super::super::aead::{self, Cipher, Context};
use super::super::format;
use super::super::image;
use super::super::kdf::{KdfParams, Policy};
use super::super::locks::NoFactors;
use super::super::vault::{clone_entries, Credential, Env, MarkRule, OpenOptions, Vault};
use super::super::{BackupLocks, ChangeOptions, Error, MemoryCounters};
use super::*;
use crate::test_dir::TempDir;

const POLICY: Policy = Policy {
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
const PASSWORD: &str = "compat-test-password";
const ID_A: &str = "kdbx:0123456789abcdef";
const ID_B: &str = "kdbx:fedcba9876543210";

fn pw() -> Password {
    Password::new(PASSWORD.as_bytes())
}

fn env() -> Env {
    Env::new(POLICY, Arc::new(MemoryCounters::default()))
}

fn create(path: &Path) -> Vault {
    Vault::create(
        env(),
        path,
        &pw(),
        Cipher::XChaCha20Poly1305,
        SMALL,
        None,
        "",
    )
    .expect("create")
    .0
}

fn open_vault(path: &Path) -> Result<Vault, Error> {
    Vault::open(
        env(),
        path,
        Credential::Password {
            password: &pw(),
            factors: &NoFactors,
        },
        OpenOptions::default(),
    )
}

fn keys_of(pairs: &[(&str, u8)]) -> Keys {
    pairs
        .iter()
        .map(|(id, byte)| ((*id).to_owned(), Zeroizing::new([*byte; 32])))
        .collect()
}

fn same(a: &Keys, b: &Keys) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.0 == y.0 && x.1[..] == y.1[..])
}

fn vk(byte: u8) -> LockedBytes {
    LockedBytes::from_slice(&[byte; 32])
}

fn secret(value: &str) -> NewEntry {
    NewEntry {
        value: SecretValue::new(value.as_bytes()),
        user: Some("admin".into()),
        note: String::new(),
        approval: Approval::Confirm,
        used_in: Vec::new(),
    }
}

fn link(vault: &Vault, id: &str, byte: u8) {
    vault
        .update_kdbx_keys(|keys| {
            keys.insert(id.to_owned(), Zeroizing::new([byte; 32]));
        })
        .unwrap();
}

#[test]
fn one_encoding_of_the_plaintext_and_nothing_else_decodes() {
    let keys = keys_of(&[(ID_A, 1), (ID_B, 2)]);
    let plain = encode(&keys).unwrap();
    assert_eq!(plain.len(), PAD);
    assert!(same(&decode(&plain).unwrap(), &keys));
    let empty = encode(&Keys::new()).unwrap();
    assert_eq!(empty.len(), PAD);
    assert!(decode(&empty).unwrap().is_empty());
    // Not ascending, twice, more padding, a non-zero pad byte, too big a count, the wrong size.
    let record = 1 + ID_A.len() + 32;
    let mut swapped = plain.to_vec();
    let (first, second) = swapped[2..2 + 2 * record].split_at_mut(record);
    first.swap_with_slice(second);
    assert!(decode(&swapped).is_none());
    let mut twice = plain.to_vec();
    twice.copy_within(2..2 + record, 2 + record);
    assert!(decode(&twice).is_none());
    let mut more = plain.to_vec();
    more.extend_from_slice(&[0; PAD]);
    assert!(decode(&more).is_none());
    let mut dirty = plain.to_vec();
    dirty[PAD - 1] = 1;
    assert!(decode(&dirty).is_none());
    let mut count = plain.to_vec();
    count[1] = (MAX_KEYS + 1) as u8;
    assert!(decode(&count).is_none());
    assert!(decode(&plain[..PAD - 1]).is_none());
    assert!(decode(&[]).is_none());
    // Ids that are no source ids cannot be written.
    let long = "kdbx:0123456789abcdef0123456789abcdef0";
    for bad in ["kdbx:", "kdbx:ABC", "kdbx:../x", "bw", long] {
        assert!(encode(&keys_of(&[(bad, 1)])).is_none(), "{bad}");
    }
    let many: Keys = (0..=MAX_KEYS)
        .map(|n| (format!("kdbx:{n:x}"), Zeroizing::new([0u8; 32])))
        .collect();
    assert!(encode(&many).is_none());
}

#[test]
fn the_file_opens_for_its_vault_and_key_only_and_every_change_is_refused() {
    let id: Id = [7; 16];
    let keys = keys_of(&[(ID_A, 1), (ID_B, 2)]);
    let file = seal(&keys, &id, &vk(1)).unwrap();
    assert!(file.len() <= MAX_FILE);
    assert!(same(&open(&file, &id, &vk(1)).unwrap(), &keys));
    // Another vault key, another vault id.
    assert_eq!(open(&file, &id, &vk(2)), Err(KeysError::Unusable));
    assert_eq!(open(&file, &[8; 16], &vk(1)), Err(KeysError::Unusable));
    // Put under another vault's id: a header rewritten to match fails the tag (the vault id is
    // in the key derivation and in the associated data).
    let mut moved = file.clone();
    moved[10..26].copy_from_slice(&[8; 16]);
    assert_eq!(open(&moved, &[8; 16], &vk(1)), Err(KeysError::Unusable));
    // Every byte counts, and so does every cut.
    for at in 0..file.len() {
        let mut changed = file.clone();
        changed[at] ^= 1;
        assert_eq!(
            open(&changed, &id, &vk(1)),
            Err(KeysError::Unusable),
            "byte {at}"
        );
    }
    for len in 0..file.len() {
        assert_eq!(
            open(&file[..len], &id, &vk(1)),
            Err(KeysError::Unusable),
            "cut {len}"
        );
    }
    let mut longer = file.clone();
    longer.push(0);
    assert_eq!(open(&longer, &id, &vk(1)), Err(KeysError::Unusable));
    // A newer version of the format is not read by guessing.
    let mut newer = file.clone();
    newer[9] = 2;
    assert_eq!(open(&newer, &id, &vk(1)), Err(KeysError::Unusable));
}

#[test]
fn every_write_is_sealed_anew_and_under_the_sub_key_only() {
    let id: Id = [7; 16];
    let keys = keys_of(&[(ID_A, 1)]);
    let one = seal(&keys, &id, &vk(1)).unwrap();
    let two = seal(&keys, &id, &vk(1)).unwrap();
    assert_ne!(one, two, "fresh salt and nonce");
    assert_eq!(one.len(), two.len());
    // A blob sealed like this, but under the raw vault key (as a record of the vault is), is
    // not accepted: the file is under its own sub-key.
    let plain = encode(&keys).unwrap();
    let mut header = Vec::new();
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&VERSION.to_be_bytes());
    header.extend_from_slice(&id);
    let aad = aad(&header);
    let ctx = Context {
        vault_id: &id,
        id: &BLOB_ID,
        aad: &aad,
    };
    let raw = aead::seal(CIPHER, &[1u8; 32], &ctx, &plain).unwrap();
    let forged = [header.as_slice(), raw.as_slice()].concat();
    assert_eq!(open(&forged, &id, &vk(1)), Err(KeysError::Unusable));
    // The same blob under the sub-key does open: the derivation is what `open` uses.
    let sub = master(&vk(1), &id);
    let right = aead::seal(CIPHER, &*sub, &ctx, &plain).unwrap();
    let right = [header.as_slice(), right.as_slice()].concat();
    assert!(same(&open(&right, &id, &vk(1)).unwrap(), &keys));
}

fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_keys_live_in_a_file_beside_the_vault_and_the_vault_holds_no_entry_for_them() {
    let dir = TempDir::new();
    let path = dir.0.join("secrets").join("vault2");
    let mut vault = create(&path);
    let keys_path = dir.0.join("secrets").join("vault2.kdbx-keys");
    assert!(vault.kdbx_keys().unwrap().is_empty(), "no file, no keys");
    assert!(!keys_path.exists());
    vault
        .put(SecretName::new("db").unwrap(), secret("pw"))
        .unwrap();
    let before = vault.status().counter;
    link(&vault, ID_A, 5);
    assert_eq!(mode(&keys_path), 0o600);
    assert_eq!(vault.status().counter, before, "the vault is not written");
    assert_eq!(vault.entries().count(), 1);
    drop(vault);
    // A new session: the keys come back from the file, the vault has its one entry only.
    let vault = open_vault(&path).unwrap();
    assert!(same(&vault.kdbx_keys().unwrap(), &keys_of(&[(ID_A, 5)])));
    assert_eq!(vault.entries().count(), 1);
    // The bytes of the key are in neither file.
    for file in [&path, &keys_path] {
        let bytes = std::fs::read(file).unwrap();
        assert!(!bytes.windows(32).any(|w| w == [5u8; 32]));
    }
    // Remove: the file stays, empty.
    vault.update_kdbx_keys(|keys| keys.clear()).unwrap();
    assert!(vault.kdbx_keys().unwrap().is_empty());
    assert!(keys_path.exists());
}

#[test]
fn a_file_of_another_vault_or_a_damaged_one_is_unusable_and_the_vault_works() {
    let dir = TempDir::new();
    let a = create(&dir.0.join("a").join("vault2"));
    let b = create(&dir.0.join("b").join("vault2"));
    link(&a, ID_A, 5);
    let file_a = dir.0.join("a").join("vault2.kdbx-keys");
    let file_b = dir.0.join("b").join("vault2.kdbx-keys");
    // Vault A's key file put beside vault B (a restore over it, a copied folder).
    std::fs::copy(&file_a, &file_b).unwrap();
    assert_eq!(b.kdbx_keys(), Err(KeysError::Unusable));
    assert_eq!(b.entries().count(), 0, "the vault itself is not affected");
    // Linking again keeps the other file beside it (as `.old`) and takes the name over.
    link(&b, ID_B, 6);
    assert!(same(&b.kdbx_keys().unwrap(), &keys_of(&[(ID_B, 6)])));
    assert_eq!(
        std::fs::read(dir.0.join("b").join("vault2.kdbx-keys.old")).unwrap(),
        std::fs::read(&file_a).unwrap()
    );
    // Garbage, a file that is too large, a link, a folder.
    std::fs::write(&file_b, b"not a key file").unwrap();
    assert_eq!(b.kdbx_keys(), Err(KeysError::Unusable));
    std::fs::write(&file_b, vec![0u8; MAX_FILE + 1]).unwrap();
    assert_eq!(b.kdbx_keys(), Err(KeysError::Unusable));
    assert!(
        b.update_kdbx_keys(|_| {}).is_err(),
        "a file too large is not replaced"
    );
    std::fs::remove_file(&file_b).unwrap();
    std::os::unix::fs::symlink(&file_a, &file_b).unwrap();
    assert_eq!(b.kdbx_keys(), Err(KeysError::Unusable));
    assert!(
        b.update_kdbx_keys(|_| {}).is_err(),
        "a link is not followed"
    );
    std::fs::remove_file(&file_b).unwrap();
    std::fs::create_dir(&file_b).unwrap();
    assert!(b.kdbx_keys().is_err());
}

#[test]
fn a_new_vault_key_seals_the_keys_again() {
    let dir = TempDir::new();
    let path = dir.0.join("vault2");
    let mut vault = create(&path);
    link(&vault, ID_A, 5);
    let before = std::fs::read(dir.0.join("vault2.kdbx-keys")).unwrap();
    vault
        .rekey(
            Some(&pw()),
            &pw(),
            None,
            &NoFactors,
            ChangeOptions::default(),
            &mut |_| {},
        )
        .unwrap();
    assert!(same(&vault.kdbx_keys().unwrap(), &keys_of(&[(ID_A, 5)])));
    assert_ne!(
        std::fs::read(dir.0.join("vault2.kdbx-keys")).unwrap(),
        before
    );
    drop(vault);
    let vault = open_vault(&path).unwrap();
    assert!(same(&vault.kdbx_keys().unwrap(), &keys_of(&[(ID_A, 5)])));
}

#[test]
fn a_crash_between_the_vault_write_and_the_new_seal_of_the_keys_loses_no_key() {
    use super::super::Phase;
    let dir = TempDir::new();
    let path = dir.0.join("vault2");
    let mut vault = create(&path);
    link(&vault, ID_A, 5);
    let keys_path = dir.0.join("vault2.kdbx-keys");
    let next_path = dir.0.join("vault2.kdbx-keys.next");
    // The disk as a power cut leaves it after the vault write and its check, before the key
    // file is sealed again: the vault has the new key, the key file the old one.
    let at_crash = std::cell::RefCell::new(None);
    vault
        .rekey(
            Some(&pw()),
            &pw(),
            None,
            &NoFactors,
            ChangeOptions::default(),
            &mut |p| {
                if p.phase == Phase::Verify && p.done == p.total {
                    *at_crash.borrow_mut() = Some((
                        std::fs::read(&keys_path).unwrap(),
                        std::fs::read(&next_path).unwrap(),
                    ));
                }
            },
        )
        .unwrap();
    // A rekey that finishes leaves no copy.
    assert!(!next_path.exists());
    drop(vault);
    let (old_seal, next) = at_crash.into_inner().expect("the check ran");
    std::fs::write(&keys_path, &old_seal).unwrap();
    std::fs::write(&next_path, &next).unwrap();
    // The next unlock reads the keys, and the next change puts them into the file.
    let vault = open_vault(&path).unwrap();
    assert!(same(&vault.kdbx_keys().unwrap(), &keys_of(&[(ID_A, 5)])));
    link(&vault, ID_B, 6);
    assert!(!next_path.exists());
    assert!(!dir.0.join("vault2.kdbx-keys.old").exists());
    assert!(open(
        &std::fs::read(&keys_path).unwrap(),
        &vault.vault_id(),
        &vault.vault_key()
    )
    .is_ok());
    assert!(same(
        &vault.kdbx_keys().unwrap(),
        &keys_of(&[(ID_A, 5), (ID_B, 6)])
    ));
    // A copy of a rekey that crashed before its vault write (another key) changes nothing.
    std::fs::write(&next_path, &next).unwrap();
    assert!(same(
        &vault.kdbx_keys().unwrap(),
        &keys_of(&[(ID_A, 5), (ID_B, 6)])
    ));
}

#[test]
fn a_patina_behind_a_rekey_of_another_does_not_drop_its_keys() {
    let dir = TempDir::new();
    let path = dir.0.join("vault2");
    let first = create(&path);
    link(&first, ID_A, 5);
    let mut second = open_vault(&path).unwrap();
    second
        .rekey(
            Some(&pw()),
            &pw(),
            None,
            &NoFactors,
            ChangeOptions::default(),
            &mut |_| {},
        )
        .unwrap();
    // `first` still has the old vault key: the file is not its to replace.
    let before = std::fs::read(dir.0.join("vault2.kdbx-keys")).unwrap();
    assert_eq!(
        first.update_kdbx_keys(|keys| {
            keys.insert(ID_B.to_owned(), Zeroizing::new([6; 32]));
        }),
        Err(KeysError::Unusable)
    );
    assert_eq!(
        std::fs::read(dir.0.join("vault2.kdbx-keys")).unwrap(),
        before
    );
    assert!(same(&second.kdbx_keys().unwrap(), &keys_of(&[(ID_A, 5)])));
}

/// What a 3.1.0 knows of a record: its name as `SecretName::new` of 3.1.0 takes it (1 to 64 of
/// `A-Z a-z 0-9 . _ -`, a letter or digit first). Everything else in a record is the same.
fn name_known_to_3_1(name: &[u8]) -> bool {
    let allowed = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
    (1..=64).contains(&name.len()) && name[0].is_ascii_alphanumeric() && name.iter().all(allowed)
}

/// Opens the bytes of a vault or backup with the structure and the record rules of 3.1.0
/// (`format.rs` and the record plaintext did not change since then) and returns the names of
/// its records; panics on a record kind 3.1.0 does not know, which it reports as "damaged".
fn names_as_3_1_reads(bytes: &[u8], vk: &LockedBytes) -> Vec<String> {
    let parsed = format::parse(bytes, &POLICY).expect("the structure of format 2");
    assert_eq!(parsed.records.len() as u32, parsed.state.entries);
    let mut names = Vec::new();
    for record in &parsed.records {
        let mut aad = parsed.preamble.encode().to_vec();
        aad.extend_from_slice(&record.id);
        aad.extend_from_slice(b"entry");
        let ctx = Context {
            vault_id: &parsed.preamble.vault_id,
            id: &record.id,
            aad: &aad,
        };
        let plain = aead::open(parsed.preamble.cipher, vk.as_slice(), &ctx, record.sealed).unwrap();
        let len = usize::from(plain[0]);
        let name = &plain[1..1 + len];
        assert!(
            name_known_to_3_1(name),
            "3.1.0 would call the vault damaged: the record {:?}",
            String::from_utf8_lossy(name)
        );
        names.push(String::from_utf8(name.to_vec()).unwrap());
    }
    assert!(image::open_records(&parsed, vk).is_ok());
    names
}

/// A vault with two entries, the KeePass keys switched on, one more write, and a backup.
fn write_compat_files(dir: &Path) {
    let mut vault = create(&dir.join("vault2"));
    vault
        .put(SecretName::new("db").unwrap(), secret("one"))
        .unwrap();
    vault
        .put(SecretName::new("web").unwrap(), secret("two"))
        .unwrap();
    link(&vault, ID_A, 5);
    vault
        .put(SecretName::new("mail").unwrap(), secret("three"))
        .unwrap();
    vault.backup(dir, &BackupLocks::All).unwrap();
}

#[test]
fn a_vault_and_a_backup_with_the_feature_on_hold_nothing_a_3_1_does_not_know() {
    let dir = TempDir::new();
    write_compat_files(&dir.0);
    let key = open_vault(&dir.0.join("vault2")).unwrap().vault_key();
    let vault = std::fs::read(dir.0.join("vault2")).unwrap();
    assert_eq!(names_as_3_1_reads(&vault, &key).len(), 3);
    let mut backups = 0;
    for file in std::fs::read_dir(&dir.0).unwrap().flatten() {
        if file.path().extension().is_some_and(|ext| ext == "pvault") {
            let bytes = std::fs::read(file.path()).unwrap();
            assert_eq!(names_as_3_1_reads(&bytes, &key).len(), 3);
            backups += 1;
        }
    }
    assert_eq!(backups, 1);
    assert!(
        dir.0.join("vault2.kdbx-keys").exists(),
        "the keys are in the file beside"
    );
}

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/vault-kdbx-keys")
}

/// The files 3.2 wrote with the feature on, kept in the repository (`testdata/vault-kdbx-keys`,
/// password `compat-test-password`): a later change cannot break the compatibility unnoticed.
/// Refresh them with the ignored test below if the format of the vault changes on purpose.
#[test]
fn the_kept_files_of_the_feature_on_read_as_3_1_reads_them() {
    let dir = TempDir::new();
    let fixture = fixture_dir();
    for name in ["vault2", "vault2.kdbx-keys"] {
        std::fs::copy(fixture.join(name), dir.0.join(name)).unwrap();
    }
    let vault = open_vault(&dir.0.join("vault2")).expect("the kept vault opens");
    assert_eq!(vault.entries().count(), 3);
    assert!(same(&vault.kdbx_keys().unwrap(), &keys_of(&[(ID_A, 5)])));
    let key = vault.vault_key();
    let bytes = std::fs::read(fixture.join("vault2")).unwrap();
    let mut names = names_as_3_1_reads(&bytes, &key);
    names.sort();
    assert_eq!(names, ["db", "mail", "web"]);
    let backup = std::fs::read(fixture.join("backup.pvault")).unwrap();
    assert_eq!(names_as_3_1_reads(&backup, &key).len(), 3);
}

/// Writes the files for the fixture folder and for `scripts/compat-3.1.sh`, which opens them
/// with a build of 3.1.0: `PATINA_COMPAT_DIR` names an empty folder.
#[test]
#[ignore = "writes files: set PATINA_COMPAT_DIR to an empty folder"]
fn write_the_compat_files() {
    let dir = std::env::var("PATINA_COMPAT_DIR").expect("PATINA_COMPAT_DIR");
    write_compat_files(Path::new(&dir));
}

/// A vault that an earlier development build wrote (the key of a KeePass file as the entry
/// `_kdbx.<hash>`): the key moves to the file when the vault opens, the entry leaves the vault
/// with its next write, a backup made in between has none of it, and all of it can be repeated.
#[test]
fn a_key_kept_inside_the_vault_by_a_development_build_moves_to_the_file() {
    let dir = TempDir::new();
    let path = dir.0.join("vault2");
    let mut vault = create(&path);
    vault
        .put(SecretName::new("db").unwrap(), secret("pw"))
        .unwrap();
    // What the development build wrote.
    let own = SecretName::stored("_kdbx.0123456789abcdef").unwrap();
    let mut entries = clone_entries(&vault.entries);
    let entry = Entry {
        value: SecretValue::new(&[9u8; 32]),
        user: None,
        note: Zeroizing::new(String::new()),
        approval: Approval::Blocked,
        created: 1,
        changed: 1,
        used_in: Vec::new(),
    };
    entries.insert(own, ([3; 16], entry));
    let written = vault
        .write_out(
            &vault.preamble,
            &vault.vk,
            &vault.slots,
            &entries,
            MarkRule::Raise,
            &mut |_| {},
        )
        .unwrap();
    vault.install(written, None, None, entries);
    drop(vault);
    let records_on_disk = |key: &LockedBytes| {
        let file = std::fs::read(&path).unwrap();
        let parsed = format::parse(&file, &POLICY).unwrap();
        image::open_records(&parsed, key).unwrap().len()
    };
    // Open: the key is in the file, the vault shows and counts the user's entry only.
    let mut vault = open_vault(&path).unwrap();
    assert!(same(&vault.kdbx_keys().unwrap(), &keys_of(&[(ID_A, 9)])));
    assert_eq!(vault.entries().count(), 1);
    assert_eq!(vault.len(), 1);
    // The open did not write the vault: the entry is still in the file ...
    let key = vault.vault_key();
    assert_eq!(records_on_disk(&key), 2);
    // ... a backup made now has none of it ...
    let backup = vault.backup(&dir.0, &BackupLocks::All).unwrap();
    assert_eq!(
        names_as_3_1_reads(&std::fs::read(&backup).unwrap(), &key),
        ["db"]
    );
    // ... and the next write of any kind leaves it out, the counter going up by one.
    let counter = vault.status().counter;
    vault
        .put(SecretName::new("web").unwrap(), secret("x"))
        .unwrap();
    assert_eq!(vault.status().counter, counter + 1);
    assert_eq!(records_on_disk(&key), 2, "db and web");
    let mut names = names_as_3_1_reads(&std::fs::read(&path).unwrap(), &key);
    names.sort();
    assert_eq!(names, ["db", "web"]);
    drop(vault);
    // Again, with the file already there: the same keys, nothing lost.
    let vault = open_vault(&path).unwrap();
    assert!(same(&vault.kdbx_keys().unwrap(), &keys_of(&[(ID_A, 9)])));
}

#[test]
fn a_restore_over_a_place_with_a_key_file_of_another_vault_leaves_that_file_unusable() {
    let dir = TempDir::new();
    let one = create(&dir.0.join("one").join("vault2"));
    link(&one, ID_A, 5);
    let backup = one.backup(&dir.0, &BackupLocks::All).unwrap();
    // Another vault lives where the backup is restored to, with a key file of its own.
    let two = dir.0.join("two").join("vault2");
    link(&create(&two), ID_B, 6);
    let restored = Vault::restore(
        env(),
        &backup,
        &two,
        Credential::Password {
            password: &pw(),
            factors: &NoFactors,
        },
        Default::default(),
    )
    .unwrap();
    // The restored vault is vault one; the key file beside is the other vault's: it is not used.
    assert_eq!(restored.vault_id(), one.vault_id());
    assert_eq!(restored.kdbx_keys(), Err(KeysError::Unusable));
}

#[test]
fn the_texts_of_the_key_file_are_in_german() {
    crate::i18n::tests::assert_translated(include_str!("../keyfile.rs"));
}
