// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::plugin7::fixtures::{component, files, MANIFEST};
use crate::ustar::{checksum, BLOCK};

fn key() -> SigningKey {
    SigningKey::generate().unwrap()
}

fn signed() -> (Vec<u8>, SigningKey) {
    let k = key();
    (
        pack(MANIFEST, files(), Some(&k))
            .unwrap()
            .to_bytes()
            .unwrap(),
        k,
    )
}

fn unsigned() -> Vec<u8> {
    pack(MANIFEST, files(), None).unwrap().to_bytes().unwrap()
}

/// The members of an archive, to change and write again.
fn members(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    ustar::read(bytes, u64::MAX, 100, |_| Some(usize::MAX))
        .unwrap()
        .into_iter()
        .map(|(n, d)| (n.to_owned(), d.to_vec()))
        .collect()
}

fn write(members: &[(String, Vec<u8>)]) -> Vec<u8> {
    let list: Vec<(&str, &[u8])> = members
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_slice()))
        .collect();
    ustar::write(&list).unwrap()
}

/// Changes header bytes of the first member and fixes its checksum.
fn patch(mut archive: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
    archive[at..at + bytes.len()].copy_from_slice(bytes);
    let sum = checksum(&archive[..BLOCK]);
    archive[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    archive
}

fn error(bytes: &[u8]) -> String {
    open(bytes).unwrap_err().to_string()
}

#[test]
fn a_package_reads_back_with_its_files_and_signer() {
    let (bytes, k) = signed();
    let p = open(&bytes).unwrap();
    assert_eq!(p.manifest.id, "demo");
    assert_eq!(p.files, files());
    assert_eq!(p.signer, Some(sign::fingerprint(&k.verifying_key())));
    assert_eq!(
        p.to_bytes().unwrap(),
        bytes,
        "writing what was read gives the same file"
    );
    let u = open(&unsigned()).unwrap();
    assert_eq!((u.signature, u.signer), (None, None));
}

#[test]
fn packing_is_deterministic_and_the_members_are_sorted() {
    assert_eq!(unsigned(), unsigned());
    let names: Vec<String> = members(&unsigned()).into_iter().map(|(n, _)| n).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    assert_eq!(
        names,
        [
            "HASHES",
            "icon.png",
            "l10n/de.ftl",
            "l10n/en.ftl",
            "plugin.toml",
            "plugin.wasm"
        ]
    );
    // Owner and time are fixed, so the bytes do not depend on who packs or when.
    let raw = unsigned();
    assert_eq!(&raw[108..124], b"0000000\x000000000\x00");
    assert_eq!(&raw[136..147], b"00000000000");
}

#[test]
fn the_hash_list_names_every_file_with_its_sha256() {
    let p = open(&unsigned()).unwrap();
    assert_eq!(p.hashes.lines().count(), 5);
    let line = p
        .hashes
        .lines()
        .find(|l| l.ends_with("  plugin.wasm"))
        .unwrap();
    assert_eq!(&line[..64], crate::plugin::repo::sha256_hex(&component()));
}

#[test]
fn changing_any_file_breaks_the_hashes() {
    for target in [
        "plugin.toml",
        "plugin.wasm",
        "icon.png",
        "l10n/en.ftl",
        "l10n/de.ftl",
    ] {
        for bytes in [unsigned(), signed().0] {
            let mut m = members(&bytes);
            let (_, data) = m.iter_mut().find(|(n, _)| n == target).unwrap();
            if target == "plugin.toml" {
                *data = data.iter().copied().chain(*b"# x\n").collect();
            } else {
                data.push(b'!');
            }
            let e = error(&write(&m));
            assert!(e.contains(target) && e.contains("HASHES"), "{target}: {e}");
        }
    }
}

#[test]
fn a_rewritten_hash_list_breaks_the_signature() {
    // An attacker changes the component and writes the matching HASHES, but cannot sign it.
    let (bytes, _) = signed();
    let mut m = members(&bytes);
    let evil = [COMPONENT_MAGIC.as_slice(), b"evil"].concat();
    m.iter_mut().find(|(n, _)| n == "plugin.wasm").unwrap().1 = evil;
    let plain: Vec<(&str, Vec<u8>)> = m
        .iter()
        .filter(|(n, _)| !["HASHES", "plugin.pub", "plugin.sig"].contains(&n.as_str()))
        .map(|(n, d)| (n.as_str(), d.clone()))
        .collect();
    let new_hashes = hash_list(plain.iter().map(|(n, d)| (*n, d.as_slice())));
    m.iter_mut().find(|(n, _)| n == "HASHES").unwrap().1 = new_hashes.into_bytes();
    assert!(
        error(&write(&m)).contains("signature"),
        "{}",
        error(&write(&m))
    );
}

#[test]
fn another_signers_key_and_signature_open_as_another_fingerprint() {
    // Replacing plugin.pub and plugin.sig by the attacker's own is a valid package of the
    // attacker: it is the remembered key (trust on first use) that refuses it.
    let (bytes, k) = signed();
    let mallory = key();
    let mut m = members(&bytes);
    let hashes = m.iter().find(|(n, _)| n == "HASHES").unwrap().1.clone();
    m.iter_mut().find(|(n, _)| n == "plugin.pub").unwrap().1 =
        sign::public_file(&mallory.verifying_key()).into_bytes();
    m.iter_mut().find(|(n, _)| n == "plugin.sig").unwrap().1 =
        sign::sign(&mallory, sign::CONTEXT_PACKAGE, &hashes)
            .unwrap()
            .into_bytes();
    let p = open(&write(&m)).unwrap();
    assert_eq!(p.signer, Some(sign::fingerprint(&mallory.verifying_key())));
    assert_ne!(p.signer, Some(sign::fingerprint(&k.verifying_key())));
    // The signature of the original signer under the attacker's key does not verify.
    let mut m = members(&bytes);
    m.iter_mut().find(|(n, _)| n == "plugin.pub").unwrap().1 =
        sign::public_file(&mallory.verifying_key()).into_bytes();
    assert!(error(&write(&m)).contains("signature"));
}

#[test]
fn damaged_signature_files_are_refused() {
    let (bytes, _) = signed();
    for name in ["plugin.pub", "plugin.sig"] {
        for change in [0usize, 1, 30, 200] {
            let mut m = members(&bytes);
            let data = &mut m.iter_mut().find(|(n, _)| n == name).unwrap().1;
            // Flip a hex digit (stays valid hex, so the signature check itself must catch it).
            let at = data.len() - 2 - change;
            data[at] = if data[at] == b'0' { b'1' } else { b'0' };
            assert!(error(&write(&m)).contains("signature"), "{name} {change}");
        }
    }
    let mut m = members(&bytes);
    m.retain(|(n, _)| n != "plugin.sig");
    assert!(error(&write(&m)).contains("only one of"));
    let mut m = members(&bytes);
    m.retain(|(n, _)| n != "plugin.pub");
    assert!(error(&write(&m)).contains("only one of"));
}

#[test]
fn names_that_could_leave_the_folder_are_refused() {
    for name in [
        "../plugin.toml",
        "/etc/passwd",
        "l10n/../plugin.wasm",
        "l10n//en.ftl",
        "./plugin.wasm",
        "a\\b.wasm",
        "l10n/en.ftl/",
        "evil/plugin.wasm",
        "PLUGIN.WASM",
        ".hidden.wasm",
        "plugin.wasm ",
        "l10n/.ftl",
        "l10n/EN.ftl",
        "~root.lua",
        "ü.lua",
    ] {
        let mut m = members(&unsigned());
        m.push((name.to_owned(), b"x".to_vec()));
        let e = error(&write(&m));
        assert!(
            e.contains("not allowed") || e.contains("damaged"),
            "{name:?}: {e}"
        );
    }
    // Links, folders, long names and a name prefix: the strict reader refuses the type.
    for (flag, what) in [
        (b'2', "symlink"),
        (b'1', "hardlink"),
        (b'5', "folder"),
        (b'x', "pax"),
        (b'L', "long"),
    ] {
        let bytes = patch(unsigned(), 156, &[flag]);
        assert!(error(&bytes).contains("not allowed"), "{what}");
    }
    assert!(error(&patch(unsigned(), 345, b"dir")).contains("not allowed"));
}

#[test]
fn sizes_that_lie_or_exceed_the_limits_are_refused_before_reading() {
    // A header that declares 8 GiB (the field holds 11 octal digits).
    assert!(error(&patch(unsigned(), 124, b"77777777777\0")).contains("too large"));
    // A declared size that runs past the end of the file.
    let raw = unsigned();
    let size_of_first: usize = 0o1000;
    assert!(size_of_first > 0);
    assert!(
        error(&patch(raw.clone(), 124, b"00000100000\0")).contains("too large")
            || error(&patch(raw, 124, b"00000100000\0")).contains("damaged")
    );
    // Base-256 sizes (an old GNU extension) are not read at all.
    assert!(error(&patch(
        unsigned(),
        124,
        &[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8]
    ))
    .contains("damaged"));
    // Each kind of file has its own limit.
    for (name, over) in [
        ("plugin.toml", MAX_MANIFEST + 1),
        ("HASHES", MAX_HASHES + 1),
        ("plugin.pub", sign::MAX_PUBLIC_FILE + 1),
        ("l10n/en.ftl", MAX_FTL + 1),
        ("icon.png", MAX_ICON + 1),
        ("plugin.wasm", MAX_COMPONENT + 1),
        ("main.lua", MAX_SCRIPT + 1),
    ] {
        let mut m = members(&unsigned());
        m.retain(|(n, _)| n != name);
        m.push((name.to_owned(), vec![b'a'; over]));
        assert!(error(&write(&m)).contains("too large"), "{name}");
    }
    // More members than any manifest can name.
    let mut m = members(&unsigned());
    for i in 0..MAX_MEMBERS {
        m.push((format!("l{i}.lua"), b"x".to_vec()));
    }
    assert!(error(&write(&m)).contains("more than"));
    // The whole file against its limit, however it is made up.
    let big = vec![0u8; MAX_ARCHIVE as usize + 1];
    assert!(error(&big).contains("too large"));
    // Packing refuses the same.
    let mut f = files();
    f.insert("plugin.wasm".into(), vec![0; MAX_COMPONENT + 1]);
    assert_eq!(
        pack(MANIFEST, f, None),
        Err(ArchiveError::TooLarge("plugin.wasm".into()))
    );
}

#[test]
fn the_members_are_exactly_the_files_of_the_manifest() {
    let mut m = members(&unsigned());
    m.push(("extra.lua".to_owned(), b"os.execute('x')".to_vec()));
    assert_eq!(
        open(&write(&m)),
        Err(ArchiveError::Unlisted("extra.lua".into()))
    );
    let mut m = members(&unsigned());
    m.retain(|(n, _)| n != "l10n/de.ftl");
    assert_eq!(
        open(&write(&m)),
        Err(ArchiveError::Missing("l10n/de.ftl".into()))
    );
    let mut m = members(&unsigned());
    m.retain(|(n, _)| n != "HASHES");
    assert_eq!(open(&write(&m)), Err(ArchiveError::NoHashes));
    let mut m = members(&unsigned());
    m.retain(|(n, _)| n != "plugin.toml");
    assert!(error(&write(&m)).contains("no plugin.toml"));
    // The same name twice.
    let mut m = members(&unsigned());
    m.push(("icon.png".to_owned(), PNG_MAGIC.to_vec()));
    assert!(error(&write(&m)).contains("twice"));
    // Packing refuses a missing or an extra file too.
    let mut f = files();
    f.remove("icon.png");
    assert!(pack(MANIFEST, f, None).is_err());
    let mut f = files();
    f.insert("more.lua".into(), vec![]);
    assert!(pack(MANIFEST, f, None).is_err());
}

#[test]
fn the_content_must_be_what_the_name_says() {
    let mut f = files();
    f.insert("plugin.wasm".into(), b"\0asm\x01\0\0\0core module".to_vec());
    let e = pack(MANIFEST, f, None).unwrap_err().to_string();
    assert!(e.contains("not a WebAssembly component"), "{e}");
    let mut f = files();
    f.insert("icon.png".into(), b"GIF89a".to_vec());
    assert!(pack(MANIFEST, f, None)
        .unwrap_err()
        .to_string()
        .contains("not a PNG"));
    let mut f = files();
    f.insert("l10n/en.ftl".into(), vec![0xff, 0xfe]);
    assert!(pack(MANIFEST, f, None)
        .unwrap_err()
        .to_string()
        .contains("UTF-8"));
}

#[test]
fn not_an_archive_at_all() {
    for bytes in [
        &b""[..],
        &[0u8; 2048],
        b"PK\x03\x04zip",
        b"\x1f\x8b\x08gzip",
        &b"x".repeat(2000),
    ] {
        assert!(
            error(bytes).contains("not a Patina plugin file") || error(bytes).contains("damaged")
        );
    }
    let mut cut = unsigned();
    cut.truncate(BLOCK + 5);
    assert!(error(&cut).contains("damaged"));
}

#[test]
fn a_script_package_holds_its_lua_files() {
    let m = MANIFEST.replace(
        "component = \"plugin.wasm\"",
        "script = \"main.lua\"\nmodules = [\"util.lua\"]",
    );
    let f = BTreeMap::from([
        ("main.lua".to_owned(), b"local u = require('util')".to_vec()),
        ("util.lua".to_owned(), b"return {}".to_vec()),
        ("icon.png".to_owned(), PNG_MAGIC.to_vec()),
        ("l10n/en.ftl".to_owned(), b"cmd-hello = Hello\n".to_vec()),
        ("l10n/de.ftl".to_owned(), b"cmd-hello = Hallo\n".to_vec()),
    ]);
    let p = pack(&m, f, None).unwrap();
    assert_eq!(
        open(&p.to_bytes().unwrap()).unwrap().manifest.modules,
        ["util.lua"]
    );
}
