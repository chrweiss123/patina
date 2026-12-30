// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::plugin7::fixtures::{self, key, signed_bytes, unsigned_bytes};
use crate::plugin7::sign::SigningKey;

const FILE: &str = "files/demo-1.0.0.patina-plugin";

/// A signed list with one package, the repository key and the package.
fn repository() -> (String, String, String, String, Vec<u8>) {
    let (repo_key, plugin_key) = (key(), key());
    let package = signed_bytes(&plugin_key);
    let entry = entry_for(&package, FILE).unwrap();
    let json = index_json("Test repository", 1000, &[entry]);
    let sig = sign::sign(&repo_key, sign::CONTEXT_INDEX, json.as_bytes()).unwrap();
    let public = sign::public_file(&repo_key.verifying_key());
    let fp = sign::fingerprint(&repo_key.verifying_key());
    (json, sig, public, fp, package)
}

#[test]
fn a_list_is_written_deterministically_and_read_back() {
    let (json, _, _, _, package) = repository();
    let again = index_json(
        "Test repository",
        1000,
        &[entry_for(&package, FILE).unwrap()],
    );
    assert_eq!(json, again);
    let index = parse_index(json.as_bytes()).unwrap();
    assert_eq!(
        (index.name.as_str(), index.generated, index.entries.len()),
        ("Test repository", 1000, 1)
    );
    let e = &index.entries[0];
    assert_eq!(
        (e.id.as_str(), e.version.as_str(), e.file.as_str()),
        ("demo", "1.0.0", FILE)
    );
    assert_eq!(e.rights, ["dock.command", "net.fetch"]);
    assert_eq!(e.net, ["api=api.example.org"]);
    assert_eq!(e.size, package.len() as u64);
    assert!(json.contains("\"format\": 7"));
}

#[test]
fn the_list_verifies_against_the_pinned_fingerprint_only() {
    let (json, sig, public, fp, _) = repository();
    let index = verify_index(json.as_bytes(), &sig, &public, &fp, Some(900)).unwrap();
    assert_eq!(index.entries.len(), 1);
    // Another key (even a valid one with a valid signature of its own) is not the pinned one.
    let other = key();
    let other_sig = sign::sign(&other, sign::CONTEXT_INDEX, json.as_bytes()).unwrap();
    let other_pub = sign::public_file(&other.verifying_key());
    assert_eq!(
        verify_index(json.as_bytes(), &other_sig, &other_pub, &fp, None),
        Err(RepoError::KeyChanged)
    );
    // The pinned key with a signature that is not for this list.
    let tampered = json.replace("Test repository", "Test repositorz");
    assert!(matches!(
        verify_index(tampered.as_bytes(), &sig, &public, &fp, None),
        Err(RepoError::BadSignature(_))
    ));
    // A flipped byte anywhere in the list.
    for at in [0, 10, json.len() / 2, json.len() - 2] {
        let mut bytes = json.clone().into_bytes();
        bytes[at] ^= 0x20;
        assert!(
            verify_index(&bytes, &sig, &public, &fp, None).is_err(),
            "{at}"
        );
    }
    // A list is signed for lists, not for packages: another context does not verify.
    let as_package = sign::sign(&key(), sign::CONTEXT_PACKAGE, json.as_bytes()).unwrap();
    assert!(verify_index(json.as_bytes(), &as_package, &public, &fp, None).is_err());
    // The wrong fingerprint text, a damaged key, a damaged signature.
    assert_eq!(
        verify_index(json.as_bytes(), &sig, &public, &"0".repeat(64), None),
        Err(RepoError::KeyChanged)
    );
    assert!(verify_index(
        json.as_bytes(),
        &sig,
        "patina-7 public-key\nzz\n",
        &fp,
        None
    )
    .is_err());
    assert!(verify_index(
        json.as_bytes(),
        "patina-7 signature\n00\n",
        &public,
        &fp,
        None
    )
    .is_err());
}

#[test]
fn an_older_list_is_a_rollback() {
    let (json, sig, public, fp, _) = repository();
    assert_eq!(
        verify_index(json.as_bytes(), &sig, &public, &fp, Some(1001)),
        Err(RepoError::Rollback {
            seen: 1001,
            got: 1000
        })
    );
    assert!(verify_index(json.as_bytes(), &sig, &public, &fp, Some(1000)).is_ok());
}

#[test]
fn a_list_of_patina_2_packages_is_refused_as_such() {
    let old = r#"{"format": 1, "name": "Old", "generated": 5, "plugins": []}"#;
    assert_eq!(parse_index(old.as_bytes()), Err(RepoError::OtherFormat(1)));
    assert!(RepoError::OtherFormat(1).to_string().contains("Patina 2"));
    // API 6 was the last of Patina 2.x; its number is no format of Patina 3.
    for other in [6, 8] {
        let list = format!(r#"{{"format": {other}, "name": "N", "generated": 5, "plugins": []}}"#);
        assert_eq!(
            parse_index(list.as_bytes()),
            Err(RepoError::OtherFormat(other))
        );
    }
}

#[test]
fn hostile_lists_are_refused() {
    let (json, _, _, _, _) = repository();
    let with = |from: &str, to: &str| {
        assert!(json.contains(from), "{from}");
        json.replace(from, to).into_bytes()
    };
    let fp64 = "a".repeat(64);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "unknown member",
            with("\"format\": 7", "\"format\": 7, \"extra\": 1"),
        ),
        (
            "unknown entry member",
            with(
                "\"license\": \"MIT\"",
                "\"license\": \"MIT\", \"run\": \"x\"",
            ),
        ),
        (
            "id with a path",
            with("\"id\": \"demo\"", "\"id\": \"../demo\""),
        ),
        (
            "version",
            with("\"version\": \"1.0.0\"", "\"version\": \"1.0\""),
        ),
        ("file traversal", with(FILE, "files/../../x.patina-plugin")),
        ("file absolute", with(FILE, "/etc/x.patina-plugin")),
        ("file wrong extension", with(FILE, "files/demo.sh")),
        ("size zero", with("\"size\":", "\"size\": 0, \"was\":")),
        ("unknown right", with("\"net.fetch\"", "\"files.write\"")),
        ("duplicate right", with("\"dock.command\"", "\"net.fetch\"")),
        (
            "bad net target",
            with("api=api.example.org", "api=127.0.0.1"),
        ),
        (
            "net without name",
            with("api=api.example.org", "=api.example.org"),
        ),
        (
            "sha256 upper case",
            with("\"sha256\": \"", "\"sha256\": \"A"),
        ),
        (
            "short key",
            with(
                &format!("\"key\": \"{}\"", signed_key(&json)),
                "\"key\": \"abc\"",
            ),
        ),
        (
            "name with a newline",
            with("Test repository", "Test\\nrepository"),
        ),
        (
            "no entries array",
            with("\"plugins\": [", "\"plugins\": {\"a\": ["),
        ),
        ("not UTF-8", vec![0xff, 0xfe, b'{']),
        ("empty", Vec::new()),
        ("an array", b"[]".to_vec()),
    ];
    for (what, bytes) in cases {
        assert!(parse_index(&bytes).is_err(), "{what}");
    }
    let _ = fp64;
    // The same plugin twice.
    let dup = {
        let mut text = json.clone();
        let entry_start = text.find("    {").unwrap();
        let entry_end = text.rfind("    }").unwrap() + 5;
        let entry = text[entry_start..entry_end].to_owned();
        text.insert_str(entry_end, &format!(",\n{entry}"));
        text
    };
    assert_eq!(
        parse_index(dup.as_bytes()),
        Err(RepoError::Duplicate("demo".into()))
    );
    // Far more entries than a list may hold, and a huge list.
    let many = format!(
        "{{\"format\": 7, \"name\": \"N\", \"generated\": 1, \"plugins\": [{}]}}",
        vec!["{}"; 600].join(",")
    );
    assert!(parse_index(many.as_bytes()).is_err());
    assert_eq!(
        parse_index(&vec![b' '; (MAX_INDEX + 1) as usize]),
        Err(RepoError::TooLarge)
    );
}

fn signed_key(json: &str) -> String {
    let at = json.find("\"key\": \"").unwrap() + 8;
    json[at..at + 64].to_owned()
}

#[test]
fn a_download_must_match_its_entry() {
    let plugin_key = key();
    let bytes = signed_bytes(&plugin_key);
    let entry = entry_for(&bytes, FILE).unwrap();
    let package = check_download(&entry, &bytes).unwrap();
    assert_eq!(package.signer.as_deref(), Some(entry.key.as_str()));
    // Size and checksum.
    let mut longer = bytes.clone();
    longer.extend([0; 512]);
    assert_eq!(check_download(&entry, &longer), Err(RepoError::Size));
    let mut flipped = bytes.clone();
    let last = flipped.len() - 700;
    flipped[last] ^= 1;
    assert_eq!(check_download(&entry, &flipped), Err(RepoError::Checksum));
    // Another valid package under this entry.
    assert!(check_download(&entry, &signed_bytes(&key())).is_err());
}

#[test]
fn the_entry_names_what_the_package_is_signed_with_and_says() {
    let bytes = signed_bytes(&key());
    let entry = entry_for(&bytes, FILE).unwrap();
    // The list says another signer / another manifest than the package: refused although the
    // size and checksum are those of the package.
    let mut wrong_key = entry.clone();
    wrong_key.key = "b".repeat(64);
    assert_eq!(
        check_download(&wrong_key, &bytes),
        Err(RepoError::PackageKey)
    );
    for (field, change) in [
        ("version", {
            let mut e = entry.clone();
            e.version = "1.0.1".into();
            e
        }),
        ("rights", {
            let mut e = entry.clone();
            e.rights.pop();
            e
        }),
        ("net targets", {
            let mut e = entry.clone();
            e.net.clear();
            e
        }),
        ("name", {
            let mut e = entry.clone();
            e.name = "Other".into();
            e
        }),
    ] {
        assert_eq!(
            check_download(&change, &bytes),
            Err(RepoError::Mismatch(field))
        );
    }
}

#[test]
fn only_signed_packages_of_api_6_are_listed_or_installed() {
    // Unsigned: not listed.
    assert_eq!(entry_for(&unsigned_bytes(), FILE), Err(RepoError::Unsigned));
    // A list entry that names an unsigned package fails the download check, too.
    let k = key();
    let signed = signed_bytes(&k);
    let mut entry = entry_for(&signed, FILE).unwrap();
    let unsigned = unsigned_bytes();
    entry.size = unsigned.len() as u64;
    entry.sha256 = crate::plugin::repo::sha256_hex(&unsigned);
    assert_eq!(check_download(&entry, &unsigned), Err(RepoError::Unsigned));
    // A package of Patina 2 (manifest.toml, a core module, minisign files) is no package.
    let two = crate::ustar::write(&[
        ("manifest.toml", b"api = 5\n"),
        ("plugin.wasm", b"\0asm\x01\0\0\0"),
    ])
    .unwrap();
    assert!(matches!(entry_for(&two, FILE), Err(RepoError::Archive(_))));
    // A package of API 5 in the new layout says what it is.
    let old = fixtures::MANIFEST.replace("api = 7", "api = 5");
    let files = fixtures::files();
    let err = crate::plugin7::archive::pack(&old, files, Some(&k))
        .unwrap_err()
        .to_string();
    assert!(err.contains("built for Patina 2.x"), "{err}");
    // So does one of API 6, the last API of Patina 2.x: it must not pass for the API of Patina 3.
    let six = fixtures::MANIFEST.replace("api = 7", "api = 6");
    let err = crate::plugin7::archive::pack(&six, fixtures::files(), Some(&k))
        .unwrap_err()
        .to_string();
    assert!(err.contains("built for Patina 2.x"), "{err}");
    // A path that leaves the repository.
    assert_eq!(
        entry_for(&signed, "../x.patina-plugin"),
        Err(RepoError::Invalid("file".into()))
    );
    let _: &SigningKey = &k;
}

#[test]
fn what_the_list_offers() {
    let (json, ..) = repository();
    let e = parse_index(json.as_bytes()).unwrap().entries.remove(0);
    assert_eq!(offer(&e, None), Offer::Install);
    assert_eq!(
        offer(&e, Some("0.9.0")),
        Offer::Update {
            from: "0.9.0".into()
        }
    );
    assert_eq!(offer(&e, Some("1.0.0")), Offer::Installed);
    assert_eq!(
        offer(&e, Some("2.0.0")),
        Offer::Older {
            installed: "2.0.0".into()
        }
    );
    assert_eq!(offer(&e, Some("x")), Offer::Replace { from: "x".into() });
}
