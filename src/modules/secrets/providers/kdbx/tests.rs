// SPDX-License-Identifier: GPL-3.0-or-later
//! The KDBX provider against real files written by KeePassXC (`testdata/kdbx/`, invented
//! data) and against changed copies of them.

use std::path::{Path, PathBuf};

use super::*;
use crate::test_dir::TempDir;

const PASSWORD: &[u8] = b"ops-day-pass";

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/kdbx")
        .join(name)
}

/// The entries every test database has (the recycle bin's entry is not listed).
fn expected() -> Vec<(String, String, String, String)> {
    let mut all = [
        ("web01", "root", "ssh://web01.example.com", "Servers"),
        (
            "db01 <primary>",
            "postgres",
            "ssh://db01.example.net",
            "Servers",
        ),
        ("Mail", "ops@example.org", "https://mail.example.org", ""),
    ]
    .iter()
    .map(|(a, b, c, d)| ((*a).into(), (*b).into(), (*c).into(), (*d).into()))
    .collect::<Vec<_>>();
    all.sort();
    all
}

/// The listed entries, sorted (KeePassXC writes a group's entries before its subgroups).
fn listed(provider: &KdbxProvider) -> Vec<(String, String, String, String)> {
    let mut entries: Vec<_> = provider
        .list()
        .unwrap()
        .entries
        .into_iter()
        .map(|e| (e.name, e.user, e.url, e.group))
        .collect();
    entries.sort();
    entries
}

fn value_of(provider: &KdbxProvider, name: &str) -> Vec<u8> {
    let listing = provider.list().unwrap();
    let entry = listing
        .entries
        .iter()
        .find(|e| e.name == name)
        .unwrap_or_else(|| panic!("{name} is listed"));
    provider.value(&entry.reference).unwrap().expose().to_vec()
}

fn check_contents(provider: &KdbxProvider) {
    assert_eq!(listed(provider), expected());
    // The current passwords, not those of the history entries.
    assert_eq!(value_of(provider, "web01"), b"W3b01-ops-day!");
    assert_eq!(
        value_of(provider, "db01 <primary>"),
        "Db01-pässwörd-ß & more".as_bytes()
    );
    assert_eq!(value_of(provider, "Mail"), b"M41l-secret");
}

#[test]
fn files_of_keepassxc_open_with_their_password() {
    for name in ["argon2id-chacha20.kdbx", "argon2d-aes.kdbx", "aes-kdf.kdbx"] {
        let provider = KdbxProvider::new(data(name));
        assert_eq!(provider.state(), ProviderState::Locked, "{name}");
        assert_eq!(provider.list().err(), Some(ProviderError::Locked));
        provider.unlock(Some(PASSWORD), None).unwrap();
        assert_eq!(provider.state(), ProviderState::Unlocked);
        check_contents(&provider);
        provider.lock().unwrap();
        assert_eq!(provider.state(), ProviderState::Locked);
        assert_eq!(provider.list().err(), Some(ProviderError::Locked));
    }
}

#[test]
fn every_key_file_format_opens_the_key_file_database() {
    for key in [
        "ops-day-raw.key",
        "ops-day-hex.key",
        "ops-day-v1.key",
        "ops-day-v2.keyx",
    ] {
        let provider = KdbxProvider::new(data("keyfile-only.kdbx"));
        provider.unlock(None, Some(&data(key))).unwrap();
        check_contents(&provider);
    }
    // Both parts needed where both were set.
    let provider = KdbxProvider::new(data("password-and-keyfile.kdbx"));
    assert_eq!(
        provider.unlock(Some(PASSWORD), None),
        Err(ProviderError::WrongKey)
    );
    assert_eq!(
        provider.unlock(None, Some(&data("ops-day-any.key"))),
        Err(ProviderError::WrongKey)
    );
    provider
        .unlock(Some(PASSWORD), Some(&data("ops-day-any.key")))
        .unwrap();
    check_contents(&provider);
}

#[test]
fn a_wrong_key_keeps_nothing() {
    let provider = KdbxProvider::new(data("argon2id-chacha20.kdbx"));
    for (password, key) in [
        (Some(&b"ops-day-pas"[..]), None),
        (Some(&b"ops-day-pass "[..]), None),
        (Some(&b""[..]), None),
        (Some(PASSWORD), Some(data("ops-day-raw.key"))),
        (None, Some(data("ops-day-raw.key"))),
        (None, None),
    ] {
        assert_eq!(
            provider.unlock(password, key.as_deref()),
            Err(ProviderError::WrongKey)
        );
        assert_eq!(provider.state(), ProviderState::Locked);
    }
}

#[test]
fn older_formats_get_a_clear_error() {
    let provider = KdbxProvider::new(data("kdbx31.kdbx"));
    assert_eq!(
        provider.unlock(Some(PASSWORD), None),
        Err(ProviderError::Unsupported("KDBX 3.1 and older"))
    );
    // A key file is no database.
    let provider = KdbxProvider::new(data("ops-day-v2.keyx"));
    assert!(matches!(
        provider.unlock(Some(PASSWORD), None),
        Err(ProviderError::Corrupt(_))
    ));
    let provider = KdbxProvider::new(data("not-there.kdbx"));
    assert_eq!(provider.state(), ProviderState::Missing);
    assert!(matches!(
        provider.unlock(Some(PASSWORD), None),
        Err(ProviderError::Unavailable(_))
    ));
}

#[test]
fn references_are_checked_and_deleted_entries_are_not_read() {
    let provider = KdbxProvider::new(data("argon2d-aes.kdbx"));
    provider.unlock(Some(PASSWORD), None).unwrap();
    // The entry in the recycle bin (its id from the generator: 0x14) and malformed ids.
    let recycled = EntryRef::new(format!("{:032x}", 0x14));
    assert_eq!(
        provider.value(&recycled).err(),
        Some(ProviderError::NotFound)
    );
    for bad in [
        "",
        "00000000000000000000000000000011 ",
        "0000000000000000000000000000001",
        "0000000000000000000000000000001G",
        "0000000000000000000000000000001A",
        "../../etc/passwd",
    ] {
        assert_eq!(
            provider.value(&EntryRef::new(bad)).err(),
            Some(ProviderError::NotFound),
            "{bad:?}"
        );
    }
    // The generator's ids: web01 is 0x11.
    let web01 = EntryRef::new(format!("{:032x}", 0x11));
    assert_eq!(provider.value(&web01).unwrap().expose(), b"W3b01-ops-day!");
}

/// A copy of a test file in a fresh folder.
fn copy(name: &str) -> (TempDir, PathBuf) {
    let dir = TempDir::new();
    let path = dir.0.join("ops-day.kdbx");
    std::fs::copy(data(name), &path).unwrap();
    (dir, path)
}

#[test]
fn a_file_saved_again_is_read_again_with_new_kdf_parameters() {
    let (_dir, path) = copy("argon2id-chacha20.kdbx");
    let provider = KdbxProvider::new(&path);
    provider.unlock(Some(PASSWORD), None).unwrap();
    check_contents(&provider);
    // Another file with the same password: other salt, other KDF, other cipher.
    std::fs::copy(data("aes-kdf.kdbx"), &path).unwrap();
    check_contents(&provider);
    // The master key changed: the kept key no longer opens it and is forgotten.
    std::fs::copy(data("keyfile-only.kdbx"), &path).unwrap();
    assert_eq!(provider.list().err(), Some(ProviderError::WrongKey));
    assert_eq!(provider.state(), ProviderState::Locked);
    // Gone: missing.
    std::fs::remove_file(&path).unwrap();
    assert_eq!(provider.state(), ProviderState::Missing);
}

#[test]
fn any_changed_byte_is_refused_before_decryption() {
    let original = std::fs::read(data("argon2d-aes.kdbx")).unwrap();
    let header = header::parse(&original).unwrap();
    let (_dir, path) = copy("argon2d-aes.kdbx");
    let provider = KdbxProvider::new(&path);
    provider.unlock(Some(PASSWORD), None).unwrap();
    // Header bytes after the KDF parameters, the hash, the HMAC, block heads and data.
    let positions = [
        header.len - 3,
        header.len + 5,
        header.len + 40,
        header.len + 64 + 3,
        header.len + 64 + 33,
        header.len + 64 + 40,
        original.len() / 2,
        original.len() - 40,
        original.len() - 1,
    ];
    for at in positions {
        // Unlocked again on the original (a changed header HMAC reads as a wrong key, which
        // forgets the key).
        std::fs::write(&path, &original).unwrap();
        if provider.state() == ProviderState::Locked {
            provider.unlock(Some(PASSWORD), None).unwrap();
        }
        let mut changed = original.clone();
        changed[at] ^= 0x01;
        std::fs::write(&path, &changed).unwrap();
        let result = provider.list();
        assert!(
            matches!(
                result,
                Err(ProviderError::Corrupt(_) | ProviderError::WrongKey)
            ),
            "byte {at}: {result:?}"
        );
    }
    // Cut at any of several places.
    for len in [0, 8, 12, header.len, header.len + 64, original.len() - 37] {
        std::fs::write(&path, &original[..len]).unwrap();
        assert!(provider.list().is_err(), "cut at {len}");
    }
    std::fs::write(&path, &original).unwrap();
    if provider.state() == ProviderState::Locked {
        provider.unlock(Some(PASSWORD), None).unwrap();
    }
    check_contents(&provider);
}

#[test]
fn a_file_over_the_size_limit_is_not_read() {
    let dir = TempDir::new();
    let path = dir.0.join("huge.kdbx");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(MAX_FILE + 1).unwrap();
    let provider = KdbxProvider::new(&path);
    assert_eq!(
        provider.unlock(Some(PASSWORD), None),
        Err(ProviderError::TooLarge("file size"))
    );
}

#[test]
fn the_composite_key_is_keepass_s() {
    // SHA-256(SHA-256("ops-day-pass")) for a password alone.
    let alone = composite_key(Some(PASSWORD), None).unwrap();
    let inner = digest::digest(&digest::SHA256, PASSWORD);
    assert_eq!(
        alone.as_slice(),
        digest::digest(&digest::SHA256, inner.as_ref()).as_ref()
    );
    let key = [7u8; 32];
    let both = composite_key(Some(PASSWORD), Some(&key)).unwrap();
    let mut joined = inner.as_ref().to_vec();
    joined.extend_from_slice(&key);
    assert_eq!(
        both.as_slice(),
        digest::digest(&digest::SHA256, &joined).as_ref()
    );
    assert_eq!(
        composite_key(None, None).err(),
        Some(ProviderError::WrongKey)
    );
}

#[test]
fn ids_and_labels() {
    let provider = KdbxProvider::new(data("argon2d-aes.kdbx"));
    assert!(provider.id().starts_with("kdbx:"));
    assert_eq!(provider.id().len(), "kdbx:".len() + 16);
    assert_ne!(provider.id(), KdbxProvider::new(data("aes-kdf.kdbx")).id());
    assert_eq!(provider.label(), "argon2d-aes.kdbx");
}

/// The key derivation against an independent implementation: OpenSSL 3.5's Argon2 (`openssl
/// kdf -keylen 32 … ARGON2ID` / `ARGON2D` with the composite key and the files' parameters)
/// gave these keys for the test files and `ops-day-pass`; with them the files open.
#[test]
fn argon2_derives_what_openssl_derives() {
    for (name, expected) in [
        (
            "argon2id-chacha20.kdbx",
            "706b2e7042c93cdb1433d494fae1605320b600dc0ae79c0c74b2c12deba8e2b4",
        ),
        (
            "argon2d-aes.kdbx",
            "a90cac6e932678c558807166bb6fd95250faf0e1d1e9dbbb267d6a70c3a890a6",
        ),
    ] {
        let file = std::fs::read(data(name)).unwrap();
        let header = header::parse(&file).unwrap();
        let kdf = kdf::Kdf::from_params(&header.kdf).unwrap();
        let composite = composite_key(Some(PASSWORD), None).unwrap();
        let derived = kdf.derive(&composite).unwrap();
        let hex: String = derived.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, expected, "{name}");
        let document = open_derived(Zeroizing::new(file), &header, &derived, None).unwrap();
        assert_eq!(document.entries.len(), 3);
    }
}

/// "Unlock with the vault": the composite key of an unlocked file opens it again (the vault
/// keeps it, never the password), a lock forgets it, a wrong one keeps nothing.
#[test]
fn the_composite_key_opens_the_file_again_and_a_lock_forgets_it() {
    let (_dir, path) = copy("password-and-keyfile.kdbx");
    let before = std::fs::read(&path).unwrap();
    let provider = KdbxProvider::new(&path);
    assert!(provider.composite().is_none());
    provider
        .unlock(Some(PASSWORD), Some(&data("ops-day-any.key")))
        .unwrap();
    let kept = provider.composite().expect("held while unlocked");
    assert_eq!(provider.remembered_key().as_deref(), Some(&*kept));
    provider.lock().unwrap();
    assert!(provider.composite().is_none() && provider.remembered_key().is_none());
    assert_eq!(provider.state(), ProviderState::Locked);
    // Without the key file at hand: the composite key alone opens it.
    let again = KdbxProvider::new(&path);
    again.unlock_with_key(kept.clone()).unwrap();
    assert_eq!(listed(&again), expected());
    let wrong = KdbxProvider::new(&path);
    assert_eq!(
        wrong.unlock_with_key(Zeroizing::new([7; 32])),
        Err(ProviderError::WrongKey)
    );
    assert!(wrong.composite().is_none());
    // Read only: nothing of this changed the file.
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn entries_carry_their_last_change_and_no_code_where_there_is_none() {
    let provider = KdbxProvider::new(data("argon2id-chacha20.kdbx"));
    provider.unlock(Some(PASSWORD), None).unwrap();
    let listing = provider.list().unwrap();
    assert!(listing
        .entries
        .iter()
        .all(|entry| entry.modified.is_some() && !entry.has_otp));
    let web01 = &listing
        .entries
        .iter()
        .find(|e| e.name == "web01")
        .unwrap()
        .reference;
    assert_eq!(provider.otp(web01, 0).err(), Some(ProviderError::NoValue));
    assert_eq!(
        provider.otp(&EntryRef::new("nope"), 0).err(),
        Some(ProviderError::NotFound)
    );
}

#[test]
fn a_lock_during_a_read_wipes_the_key_at_once_and_the_read_gives_nothing() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    let provider = KdbxProvider::new(data("argon2id-chacha20.kdbx"));
    provider.unlock(Some(PASSWORD), None).unwrap();
    let locked = Arc::new(AtomicBool::new(false));
    let (inside_tx, inside_rx) = mpsc::channel::<()>();
    let inside_tx = std::sync::Mutex::new(inside_tx);
    let flag = locked.clone();
    *provider.pause.lock().unwrap() = Some(Box::new(move || {
        let _ = inside_tx.lock().unwrap().send(());
        // Waits for the lock call below (at most a generous ten seconds: a lock that cannot
        // get in fails the assertions).
        let until = Instant::now() + Duration::from_secs(10);
        while !flag.load(Ordering::SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }));
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| provider.list());
        inside_rx.recv_timeout(Duration::from_secs(60)).unwrap();
        let started = Instant::now();
        provider.lock().unwrap();
        locked.store(true, Ordering::SeqCst);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the lock waited for the read"
        );
        assert_eq!(provider.state(), ProviderState::Locked);
        assert!(provider.composite().is_none());
        assert_eq!(reader.join().unwrap().err(), Some(ProviderError::Locked));
    });
    assert!(provider.composite().is_none());
}
