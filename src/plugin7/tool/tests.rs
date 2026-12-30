// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::test_dir::TempDir;
use std::os::unix::fs::PermissionsExt;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn opts(positional: &[&Path], key: Option<&Path>) -> Opts {
    Opts {
        positional: positional.iter().map(|p| p.to_path_buf()).collect(),
        key: key.map(Path::to_path_buf),
        ..Opts::default()
    }
}

/// A folder as an author has it: plugin.toml, l10n/ and the component next to them.
fn hello_dir(tmp: &Path) -> PathBuf {
    let dir = tmp.join("hello");
    let src = root().join("examples/plugins/api7/hello");
    fs::create_dir_all(dir.join("l10n")).unwrap();
    for f in ["plugin.toml", "l10n/en.ftl", "l10n/de.ftl"] {
        fs::copy(src.join(f), dir.join(f)).unwrap();
    }
    fs::copy(
        root().join("testdata/plugins/hello7.wasm"),
        dir.join("plugin.wasm"),
    )
    .unwrap();
    dir
}

fn ok(r: Report) -> Vec<String> {
    let (ok, lines) = r.unwrap();
    assert!(ok, "{lines:?}");
    lines
}

fn bad(r: Report) -> String {
    let (ok, lines) = r.unwrap();
    assert!(!ok, "{lines:?}");
    lines.join("\n")
}

fn keys(tmp: &Path, name: &str) -> (PathBuf, PathBuf) {
    let prefix = tmp.join(name);
    ok(keygen(&opts(&[&prefix], None)));
    (with_ext(&prefix, "key"), with_ext(&prefix, "pub"))
}

#[test]
fn keygen_makes_private_keys_and_never_overwrites() {
    let tmp = TempDir::new();
    let (secret, public) = keys(&tmp, "author");
    assert_eq!(
        fs::metadata(&secret).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(fs::read_to_string(&secret)
        .unwrap()
        .starts_with("patina-7 secret-key\n"));
    let fp = ok(fingerprint(&opts(&[&public], None)));
    assert_eq!(fp[0].replace(' ', "").len(), 64);
    // The secret key file gives the same public key.
    let key = secret_key(&secret).unwrap();
    assert_eq!(
        sign::fingerprint(&key.verifying_key()),
        fp[0].replace(' ', "")
    );
    let again = keygen(&opts(&[&tmp.join("author")], None));
    assert!(again.unwrap_err().contains("could not create"));
    assert_eq!(secret_key(&secret).unwrap().seed(), key.seed());
}

#[test]
fn a_package_is_packed_signed_verified_and_signed_again() {
    let tmp = TempDir::new();
    let dir = hello_dir(&tmp);
    let (secret, public) = keys(&tmp, "author");
    let (other, _) = keys(&tmp, "other");
    let out = tmp.join("hello.patina-plugin");
    // Unsigned, then signed in place.
    let lines = ok(pack(&opts(&[&dir, &out], None)));
    assert!(lines.iter().any(|l| l == "not signed"), "{lines:?}");
    assert!(ok(verify(&opts(&[&out], None)))
        .iter()
        .any(|l| l.contains("not signed")));
    ok(sign_file(&opts(&[&out], Some(&secret))));
    let signed = ok(verify(&opts(&[&out], None)));
    let want = ok(fingerprint(&opts(&[&public], None)));
    assert!(
        signed
            .iter()
            .any(|l| l == &format!("signed by {}", want[0])),
        "{signed:?}"
    );
    assert_eq!(ok(fingerprint(&opts(&[&out], None))), want);
    // Another key signs it again: the signer changes.
    ok(sign_file(&opts(&[&out], Some(&other))));
    assert_ne!(ok(fingerprint(&opts(&[&out], None))), want);
    // Packing with a key signs at once; the unsigned fingerprint says so.
    let out2 = tmp.join("hello2.patina-plugin");
    ok(pack(&opts(&[&dir, &out2], Some(&secret))));
    assert_eq!(ok(fingerprint(&opts(&[&out2], None))), want);
    let unsigned = tmp.join("u.patina-plugin");
    ok(pack(&opts(&[&dir, &unsigned], None)));
    assert!(bad(fingerprint(&opts(&[&unsigned], None))).contains("not signed"));
    // The same folder packs to the same unsigned bytes.
    let again = tmp.join("u2.patina-plugin");
    ok(pack(&opts(&[&dir, &again], None)));
    assert_eq!(fs::read(&unsigned).unwrap(), fs::read(&again).unwrap());
}

#[test]
fn verify_catches_a_changed_package() {
    let tmp = TempDir::new();
    let dir = hello_dir(&tmp);
    let (secret, _) = keys(&tmp, "author");
    let out = tmp.join("hello.patina-plugin");
    ok(pack(&opts(&[&dir, &out], Some(&secret))));
    let good = fs::read(&out).unwrap();
    // A bit flipped in the component, in the manifest, in the signature.
    for needle in [&b"component"[..], b"Say hello", b"patina-7 signature"] {
        let at = good.windows(needle.len()).position(|w| w == needle);
        let Some(at) = at else { continue };
        let mut bytes = good.clone();
        bytes[at + 1] ^= 0x01;
        fs::write(&out, &bytes).unwrap();
        let (ok, lines) = verify(&opts(&[&out], None)).unwrap();
        assert!(
            !ok && lines[0].starts_with("Problem"),
            "{needle:?}: {lines:?}"
        );
    }
    // Garbage is a problem, not a crash.
    fs::write(&out, b"hello").unwrap();
    assert!(verify(&opts(&[&out], None)).is_err() || !verify(&opts(&[&out], None)).unwrap().0);
}

#[test]
fn a_component_that_uses_more_than_its_rights_is_not_packed() {
    let tmp = TempDir::new();
    let dir = hello_dir(&tmp);
    // Drop the right of the notice the component shows: its import of the toast interface is now
    // beyond the manifest.
    let text = fs::read_to_string(dir.join("plugin.toml")).unwrap();
    let cut = text.replace(
        "[[rights]]\nid = \"ui.toast\"\nwhy = \"Shows a notice when you say hello.\"\n\n",
        "",
    );
    assert_ne!(text, cut);
    fs::write(dir.join("plugin.toml"), cut).unwrap();
    let out = tmp.join("hello.patina-plugin");
    let e = bad(pack(&opts(&[&dir, &out], None)));
    assert!(
        e.contains("patina:plugin/toast") && e.contains("ui.toast"),
        "{e}"
    );
    assert!(!out.exists());
}

#[test]
fn files_come_from_the_folder_and_never_through_links() {
    let tmp = TempDir::new();
    let dir = hello_dir(&tmp);
    let out = tmp.join("hello.patina-plugin");
    // The component from another place (the build folder).
    let build = tmp.join("target.wasm");
    fs::rename(dir.join("plugin.wasm"), &build).unwrap();
    assert!(pack(&opts(&[&dir, &out], None)).is_err());
    let mut o = opts(&[&dir, &out], None);
    o.component = Some(build.clone());
    ok(pack(&o));
    // A link in the folder is refused, not followed.
    std::os::unix::fs::symlink(&build, dir.join("plugin.wasm")).unwrap();
    let e = pack(&opts(&[&dir, &out], None)).unwrap_err();
    assert!(e.contains("not a regular file"), "{e}");
    // A missing l10n file and a broken manifest name the file.
    fs::remove_file(dir.join("plugin.wasm")).unwrap();
    fs::copy(&build, dir.join("plugin.wasm")).unwrap();
    fs::remove_file(dir.join("l10n/de.ftl")).unwrap();
    assert!(pack(&opts(&[&dir, &out], None))
        .unwrap_err()
        .contains("de.ftl"));
    fs::write(dir.join("plugin.toml"), "api = 7\nunknown = 1\n").unwrap();
    assert!(pack(&opts(&[&dir, &out], None))
        .unwrap_err()
        .contains("unknown field"));
}

#[test]
fn scripts_must_be_source_text() {
    let tmp = TempDir::new();
    let dir = tmp.join("lua");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("plugin.toml"),
        "id = \"scripted\"\nname = \"Scripted\"\nversion = \"1.0.0\"\napi = 7\nauthors = [\"A\"]\nlicense = \"MIT\"\ndescription = \"d\"\nscript = \"main.lua\"\n",
    )
    .unwrap();
    fs::write(dir.join("main.lua"), "print('hi')\n").unwrap();
    let out = tmp.join("s.patina-plugin");
    ok(pack(&opts(&[&dir, &out], None)));
    fs::write(dir.join("main.lua"), b"\x1bLuaS\0\0").unwrap();
    assert!(bad(pack(&opts(&[&dir, &out], None))).contains("compiled Lua"));
}

#[test]
fn messages_named_by_the_manifest_must_exist() {
    let tmp = TempDir::new();
    let dir = hello_dir(&tmp);
    let text = fs::read_to_string(root().join("testdata/plugin7/manifest/good/full.toml")).unwrap();
    // The full manifest needs a lot of files; use its settings with the hello component.
    let m = manifest::parse(&text).unwrap();
    let files = BTreeMap::from([(
        "l10n/en.ftl".to_owned(),
        b"settings-general = General\n".to_vec(),
    )]);
    let missing = missing_messages(&m, &files);
    assert!(
        missing.iter().any(|l| l.contains("\"setting-interval\"")),
        "{missing:?}"
    );
    assert!(!missing.iter().any(|l| l.contains("settings-general")));
    assert_eq!(
        missing.len(),
        missing
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    );
    let _ = dir;
}

/// A repository folder with the example plugin signed by the plugin key.
fn repository(tmp: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let dir = hello_dir(tmp);
    let (plugin_key, _) = keys(tmp, "plugin");
    let (repo_key, repo_pub) = keys(tmp, "repo");
    let repo_dir = tmp.join("repo");
    fs::create_dir_all(repo_dir.join("files")).unwrap();
    ok(pack(&opts(
        &[&dir, &repo_dir.join("files/hello-1.0.0.patina-plugin")],
        Some(&plugin_key),
    )));
    let mut o = opts(&[&repo_dir], Some(&repo_key));
    o.generated = Some(1000);
    o.name = Some("Test".to_owned());
    ok(index(&o));
    (repo_dir, repo_key, repo_pub)
}

#[test]
fn a_repository_is_indexed_signed_and_verified_offline() {
    let tmp = TempDir::new();
    let (repo_dir, _, repo_pub) = repository(&tmp);
    for f in [
        "index.json",
        "index.json.sig",
        "repo.pub",
        "files/hello-1.0.0.patina-plugin",
    ] {
        assert!(repo_dir.join(f).is_file(), "{f}");
    }
    let lines = ok(verify(&opts(&[&repo_dir], None)));
    assert!(
        lines.iter().any(|l| l.contains("OK  hello 1.0.0")),
        "{lines:?}"
    );
    // Pinned to the fingerprint of the key, spaced or not; another one is refused.
    let fp = ok(fingerprint(&opts(&[&repo_pub], None)))[0].clone();
    let mut o = opts(&[&repo_dir], None);
    o.fingerprint = Some(fp);
    ok(verify(&o));
    o.fingerprint = Some("0".repeat(64));
    assert!(bad(verify(&o)).contains("not the pinned one"));
    // The list is the same bytes for the same input (but for the signature).
    let first = fs::read(repo_dir.join("index.json")).unwrap();
    let (_, repo_key2) = (0, repo_dir.parent().unwrap().join("repo.key"));
    let mut o2 = opts(&[&repo_dir], Some(&repo_key2));
    o2.generated = Some(1000);
    o2.name = Some("Test".to_owned());
    ok(index(&o2));
    assert_eq!(first, fs::read(repo_dir.join("index.json")).unwrap());
}

#[test]
fn a_tampered_repository_fails_verification() {
    let tmp = TempDir::new();
    let (repo_dir, ..) = repository(&tmp);
    let index_path = repo_dir.join("index.json");
    let original = fs::read_to_string(&index_path).unwrap();
    fs::write(&index_path, original.replace("\"Test\"", "\"Evil\"")).unwrap();
    assert!(bad(verify(&opts(&[&repo_dir], None))).contains("signature"));
    fs::write(&index_path, &original).unwrap();
    ok(verify(&opts(&[&repo_dir], None)));
    // A changed package in files/.
    let pkg = repo_dir.join("files/hello-1.0.0.patina-plugin");
    let mut bytes = fs::read(&pkg).unwrap();
    let at = bytes.len() / 2;
    bytes[at] ^= 1;
    fs::write(&pkg, &bytes).unwrap();
    assert!(bad(verify(&opts(&[&repo_dir], None))).contains("hello 1.0.0"));
    // A package in files/ that the list does not name.
    fs::write(&pkg, original.as_bytes()).unwrap();
    let dir = hello_dir(&tmp.join("second"));
    let (extra_key, _) = keys(&tmp, "extra");
    ok(pack(&opts(
        &[&dir, &repo_dir.join("files/other-1.0.0.patina-plugin")],
        Some(&extra_key),
    )));
    assert!(bad(verify(&opts(&[&repo_dir], None))).contains("not in the list"));
}

#[test]
fn an_unsigned_or_twice_listed_package_is_not_indexed() {
    let tmp = TempDir::new();
    let dir = hello_dir(&tmp);
    let (repo_key, _) = keys(&tmp, "repo");
    let repo_dir = tmp.join("repo");
    fs::create_dir_all(repo_dir.join("files")).unwrap();
    ok(pack(&opts(
        &[&dir, &repo_dir.join("files/hello-1.0.0.patina-plugin")],
        None,
    )));
    let e = index(&opts(&[&repo_dir], Some(&repo_key))).unwrap_err();
    assert!(e.contains("not signed"), "{e}");
    assert!(!repo_dir.join("index.json").exists());
    let (k, _) = keys(&tmp, "plugin");
    ok(pack(&opts(
        &[&dir, &repo_dir.join("files/hello-1.0.0.patina-plugin")],
        Some(&k),
    )));
    ok(pack(&opts(
        &[&dir, &repo_dir.join("files/hello-1.0.1.patina-plugin")],
        Some(&k),
    )));
    let e = index(&opts(&[&repo_dir], Some(&repo_key))).unwrap_err();
    assert!(e.contains("twice"), "{e}");
}

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn only_api_6_invocations_are_taken_here() {
    let tmp = TempDir::new();
    let dir = hello_dir(&tmp);
    let (secret, _) = keys(&tmp, "author");
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    // Taken: new commands, a folder with plugin.toml, a key of API 7.
    assert!(is_api7(&args(&["keygen", "x"])));
    assert!(is_api7(&args(&["fingerprint", "x"])));
    assert!(is_api7(&args(&["pack", &s(&dir), "out"])));
    assert!(is_api7(&args(&["sign", "f", "--key", &s(&secret)])));
    assert!(is_api7(&args(&["index", "d", "--key", &s(&secret)])));
    // Left to the tool of API 1 to 5: a folder with manifest.toml, a minisign key, nothing.
    let old = tmp.join("old");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("manifest.toml"), "api = 5\n").unwrap();
    assert!(!is_api7(&args(&["pack", &s(&old), "m.wasm", "out"])));
    let minisign = tmp.join("minisign.key");
    fs::write(&minisign, "untrusted comment: minisign secret key\nRWR\n").unwrap();
    assert!(!is_api7(&args(&[
        "sign",
        "f",
        "--key",
        &s(&minisign),
        "--pub",
        "p"
    ])));
    assert!(!is_api7(&args(&[
        "index",
        "d",
        "--key",
        &s(&minisign),
        "--pub",
        "p"
    ])));
    assert!(!is_api7(&args(&["verify", &s(&old)])));
    assert!(!is_api7(&args(&[])));
    assert!(!is_api7(&args(&["frobnicate"])));
    assert_eq!(run(&args(&["help6"])), Some(0));
    assert_eq!(run(&args(&["frobnicate"])), None);
    // Wrong arguments are exit code 2, not a panic.
    assert_eq!(run(&args(&["keygen"])), Some(2));
    assert_eq!(run(&args(&["fingerprint", "a", "b"])), Some(2));
    assert!(parse(&args(&["pack", "--key"])).is_err());
    assert!(parse(&args(&["pack", "--nope", "x"])).is_err());
    assert!(parse(&args(&["pack", "--key", "a", "--key", "b"])).is_err());
}
