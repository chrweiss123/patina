// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::plugin::fixtures::{key, manifest, small};
use crate::plugin::sign::SigningKey;
use crate::test_dir::TempDir;
use std::os::unix::fs::PermissionsExt;

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

const API: (&str, &str) = ("api", "api.example.org");

fn v(version: &str, rights: &[&str], net: &[(&str, &str)], k: Option<&SigningKey>) -> Vec<u8> {
    small(&manifest(version, rights, net), k)
}

fn install(
    data: &Path,
    bytes: &[u8],
    granted: &[&str],
    targets: &[&str],
) -> Result<Installed, InstallError> {
    let review = inspect(bytes, data)?;
    commit(
        &review,
        Some(&set(granted)),
        Some(&set(targets)),
        true,
        data,
        100,
    )
}

#[test]
fn an_install_is_private_verified_and_keeps_consent_apart() {
    let data = TempDir::missing("patina");
    let k = key();
    let bytes = v("1.0.0", &["log", "net.fetch"], &[API], Some(&k));
    let installed = install(
        &data,
        &bytes,
        &["log", "net.fetch"],
        &["api=api.example.org"],
    )
    .unwrap();
    assert!(installed.enabled());
    assert_eq!(installed.consent.granted, set(&["log", "net.fetch"]));
    assert_eq!(installed.consent.targets, set(&["api=api.example.org"]));
    assert_eq!(mode(&plugins_dir(&data)), 0o700);
    assert_eq!(mode(&installed.dir), 0o700);
    for file in [
        "plugin.toml",
        "plugin.wasm",
        "HASHES",
        "plugin.pub",
        "plugin.sig",
    ] {
        assert_eq!(mode(&installed.dir.join(file)), 0o600, "{file}");
    }
    // The consent is not in the package folder.
    assert!(!installed.dir.join("consent.toml").exists());
    assert_eq!(mode(&consent_path(&data, "demo")), 0o600);
    let (listed, problems) = list(&data);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].package, installed.package);
    assert_eq!(listed[0].consent, installed.consent);
    // The key is remembered as a fingerprint.
    let keys = read_keys(&data).unwrap();
    assert_eq!(
        keys.get("demo"),
        Some(sign::fingerprint(&k.verifying_key()).as_str())
    );
    // The folder with l10n files keeps its sub-folder private too.
    let full = crate::plugin::fixtures::signed_bytes(&k);
    let data2 = TempDir::missing("patina");
    let review = inspect(&full, &data2).unwrap();
    let i = commit(
        &review,
        Some(&set(&["dock.command"])),
        Some(&set(&[])),
        false,
        &data2,
        1,
    )
    .unwrap();
    assert_eq!(mode(&i.dir.join("l10n")), 0o700);
    assert_eq!(mode(&i.dir.join("l10n/en.ftl")), 0o600);
    assert_eq!(list(&data2).0.len(), 1);
}

#[test]
fn only_what_the_manifest_asks_for_can_be_granted() {
    let data = TempDir::missing("patina");
    let bytes = v("1.0.0", &["log", "net.fetch"], &[API], Some(&key()));
    let review = inspect(&bytes, &data).unwrap();
    assert_eq!(review.need, Need::Fresh);
    assert_eq!(
        commit(&review, None, None, false, &data, 1).unwrap_err(),
        InstallError::ConsentNeeded
    );
    let e = commit(&review, Some(&set(&["files.write"])), None, false, &data, 1).unwrap_err();
    assert!(matches!(e, InstallError::NotAsked(_)), "{e}");
    let e = commit(
        &review,
        Some(&set(&["log"])),
        Some(&set(&["other=evil.example.org"])),
        false,
        &data,
        1,
    )
    .unwrap_err();
    assert!(matches!(e, InstallError::NotAsked(_)), "{e}");
    // Nothing was written by the refusals.
    assert!(!plugins_dir(&data).join("demo").exists());
    assert!(!consent_path(&data, "demo").exists());
    // A target without net.fetch is dropped.
    let i = commit(
        &review,
        Some(&set(&["log"])),
        Some(&set(&["api=api.example.org"])),
        false,
        &data,
        1,
    )
    .unwrap();
    assert!(i.consent.targets.is_empty());
}

#[test]
fn an_update_keeps_the_consent_when_it_asks_for_nothing_new() {
    let data = TempDir::missing("patina");
    let k = key();
    install(
        &data,
        &v("1.0.0", &["log", "store", "net.fetch"], &[API], Some(&k)),
        &["log", "net.fetch"],
        &["api=api.example.org"],
    )
    .unwrap();
    set_enabled(&data, "demo", false).unwrap();
    // Version 1.1.0 asks for fewer rights: nothing new.
    let update = v("1.1.0", &["log", "net.fetch"], &[API], Some(&k));
    let review = inspect(&update, &data).unwrap();
    assert_eq!(review.need, Need::Keep);
    assert_eq!(review.installed_version.as_deref(), Some("1.0.0"));
    let i = commit(&review, None, None, false, &data, 200).unwrap();
    assert_eq!(i.package.manifest.version, "1.1.0");
    assert_eq!(i.consent.granted, set(&["log", "net.fetch"]));
    assert_eq!(i.consent.targets, set(&["api=api.example.org"]));
    assert!(!i.enabled(), "a plugin the user switched off stays off");
    assert_eq!(i.consent.installed, 100, "the first install time stays");
    assert_eq!(read_consent(&data, "demo"), i.consent);
    assert_eq!(i.consent.version, "1.1.0");
}

#[test]
fn an_update_that_asks_for_something_new_asks_again() {
    let data = TempDir::missing("patina");
    let k = key();
    install(&data, &v("1.0.0", &["log"], &[], Some(&k)), &["log"], &[]).unwrap();
    // A new right.
    let more = v("1.1.0", &["log", "store"], &[], Some(&k));
    let review = inspect(&more, &data).unwrap();
    assert_eq!(
        review.need,
        Need::Again {
            rights: vec!["store".into()],
            targets: vec![]
        }
    );
    assert_eq!(
        commit(&review, None, None, false, &data, 2).unwrap_err(),
        InstallError::ConsentNeeded
    );
    // Until then the old version and its consent stay.
    assert_eq!(
        load(&data, "demo").unwrap().package.manifest.version,
        "1.0.0"
    );
    let i = commit(
        &review,
        Some(&set(&["log", "store"])),
        Some(&set(&[])),
        false,
        &data,
        2,
    )
    .unwrap();
    assert_eq!(i.consent.granted, set(&["log", "store"]));
    // A new target, and a target whose host changed.
    let net = v("1.2.0", &["log", "store", "net.fetch"], &[API], Some(&k));
    let review = inspect(&net, &data).unwrap();
    assert_eq!(
        review.need,
        Need::Again {
            rights: vec!["net.fetch".into()],
            targets: vec!["api=api.example.org".into()]
        }
    );
    commit(
        &review,
        Some(&set(&["log", "net.fetch"])),
        Some(&set(&["api=api.example.org"])),
        false,
        &data,
        3,
    )
    .unwrap();
    let moved = v(
        "1.3.0",
        &["log", "store", "net.fetch"],
        &[("api", "other.example.org")],
        Some(&k),
    );
    let review = inspect(&moved, &data).unwrap();
    assert_eq!(
        review.need,
        Need::Again {
            rights: vec![],
            targets: vec!["api=other.example.org".into()]
        }
    );
    // A right that was dropped and asked again later is asked again.
    let dropped = v("1.4.0", &["log"], &[], Some(&k));
    let review = inspect(&dropped, &data).unwrap();
    assert_eq!(review.need, Need::Keep);
    commit(&review, None, None, false, &data, 4).unwrap();
    let again = v("1.5.0", &["log", "store"], &[], Some(&k));
    assert!(matches!(
        inspect(&again, &data).unwrap().need,
        Need::Again { .. }
    ));
    // A downgrade of the asked set keeps nothing that was not granted before.
    assert_eq!(load(&data, "demo").unwrap().consent.granted, set(&["log"]));
}

#[test]
fn a_changed_or_missing_signature_needs_an_explicit_yes() {
    let data = TempDir::missing("patina");
    let (a, b) = (key(), key());
    install(&data, &v("1.0.0", &["log"], &[], Some(&a)), &["log"], &[]).unwrap();
    // Same key: fine.
    let same = inspect(&v("1.0.1", &["log"], &[], Some(&a)), &data).unwrap();
    assert!(matches!(same.trust, Trust::Known { .. }) && !same.danger());
    // Another key.
    let other = inspect(&v("1.0.2", &["log"], &[], Some(&b)), &data).unwrap();
    assert!(matches!(other.trust, Trust::Changed { .. }) && other.danger());
    assert_eq!(
        commit(&other, None, None, false, &data, 1).unwrap_err(),
        InstallError::Danger
    );
    assert_eq!(
        load(&data, "demo").unwrap().package.manifest.version,
        "1.0.0"
    );
    // Unsigned where it was signed.
    let unsigned = inspect(&v("1.0.3", &["log"], &[], None), &data).unwrap();
    assert_eq!(unsigned.trust, Trust::Unsigned { was_signed: true });
    assert_eq!(
        commit(&unsigned, None, None, false, &data, 1).unwrap_err(),
        InstallError::Danger
    );
    // Another key or no signature inherits nothing the user granted: every right is asked for
    // again, and "yes" to the danger alone installs nothing.
    assert_eq!(other.need, Need::Fresh);
    assert_eq!(unsigned.need, Need::Fresh);
    assert_eq!(
        commit(&other, None, None, true, &data, 5).unwrap_err(),
        InstallError::ConsentNeeded
    );
    // With the yes, the new key is remembered; the old one no longer installs silently.
    commit(
        &other,
        Some(&set(&["log"])),
        Some(&set(&[])),
        true,
        &data,
        5,
    )
    .unwrap();
    let keys = read_keys(&data).unwrap();
    assert_eq!(
        keys.get("demo"),
        Some(sign::fingerprint(&b.verifying_key()).as_str())
    );
    assert!(inspect(&v("1.0.4", &["log"], &[], Some(&a)), &data)
        .unwrap()
        .danger());
}

#[test]
fn a_package_that_did_not_install_leaves_neither_files_nor_a_key() {
    let data = TempDir::missing("patina");
    let k = key();
    let review = inspect(&v("1.0.0", &["log"], &[], Some(&k)), &data).unwrap();
    // A file in the way of the staging folder's parent: the install fails after nothing is kept.
    fs::create_dir_all(&*data).unwrap();
    fs::write(plugins_dir(&data), b"not a folder").unwrap();
    assert!(commit(
        &review,
        Some(&set(&["log"])),
        Some(&set(&[])),
        false,
        &data,
        1
    )
    .is_err());
    assert!(read_keys(&data).unwrap().get("demo").is_none());
    assert!(!consent_path(&data, "demo").exists());
}

#[test]
fn files_changed_on_disk_keep_the_plugin_from_loading() {
    let k = key();
    let setup = || {
        let data = TempDir::missing("patina");
        let full = crate::plugin::fixtures::signed_bytes(&k);
        let review = inspect(&full, &data).unwrap();
        commit(
            &review,
            Some(&set(&["dock.command"])),
            Some(&set(&[])),
            false,
            &data,
            1,
        )
        .unwrap();
        assert!(list(&data).1.is_empty());
        data
    };
    let problem = |data: &Path| list(data).1.join("; ");
    let dir = |data: &Path| plugins_dir(data).join("demo");
    // A changed component, manifest, text.
    for file in ["plugin.wasm", "plugin.toml", "l10n/en.ftl", "icon.png"] {
        let data = setup();
        let path = dir(&data).join(file);
        let mut bytes = fs::read(&path).unwrap();
        bytes.push(b' ');
        fs::write(&path, bytes).unwrap();
        let p = problem(&data);
        assert!(p.contains("demo") && p.contains("HASHES"), "{file}: {p}");
        assert!(list(&data).0.is_empty());
    }
    // A missing file, a stray file, a stray folder, a link instead of a file.
    let data = setup();
    fs::remove_file(dir(&data).join("l10n/de.ftl")).unwrap();
    assert!(problem(&data).contains("de.ftl"), "{}", problem(&data));
    let data = setup();
    fs::write(dir(&data).join("evil.lua"), b"x").unwrap();
    assert!(problem(&data).contains("evil.lua"), "{}", problem(&data));
    let data = setup();
    fs::create_dir(dir(&data).join("sub")).unwrap();
    assert!(
        problem(&data).contains("not a plain file"),
        "{}",
        problem(&data)
    );
    let data = setup();
    let wasm = dir(&data).join("plugin.wasm");
    let bytes = fs::read(&wasm).unwrap();
    fs::remove_file(&wasm).unwrap();
    let outside = data.join("outside.wasm");
    fs::write(&outside, bytes).unwrap();
    std::os::unix::fs::symlink(&outside, &wasm).unwrap();
    assert!(
        problem(&data).contains("not a plain file"),
        "{}",
        problem(&data)
    );
    // The whole folder replaced by another valid package of another signer.
    let data = setup();
    let other = crate::plugin::fixtures::signed_bytes(&key());
    let foreign = archive::open(&other).unwrap();
    fs::remove_dir_all(dir(&data)).unwrap();
    write_package_for_test(&dir(&data), &foreign);
    assert!(
        problem(&data).contains("not the remembered one"),
        "{}",
        problem(&data)
    );
}

fn write_package_for_test(dir: &Path, p: &Package) {
    fs::create_dir_all(dir.join("l10n")).unwrap();
    for (name, data) in package_members(p) {
        fs::write(dir.join(name), data).unwrap();
    }
}

#[test]
fn the_consent_file_cannot_widen_what_the_manifest_asks() {
    let data = TempDir::missing("patina");
    install(
        &data,
        &v("1.0.0", &["log"], &[], Some(&key())),
        &["log"],
        &[],
    )
    .unwrap();
    fs::write(
        consent_path(&data, "demo"),
        "enabled = true\nversion = \"1.0.0\"\nasked = [\"log\", \"files.write\"]\nasked_targets = []\ngranted = [\"log\", \"files.write\", \"net.fetch\"]\ntargets = [\"x=evil.example.org\"]\ninstalled = 1\n",
    )
    .unwrap();
    let i = load(&data, "demo").unwrap();
    assert_eq!(i.consent.granted, set(&["log"]));
    assert!(i.consent.targets.is_empty());
    assert_eq!(i.consent.asked, set(&["log"]));
    // A broken or unknown-keyed consent file grants nothing and switches off.
    for text in [
        "",
        "enabled = \"yes\"",
        "enabled = true\nextra = 1\n",
        "\u{0}\u{1}",
        "enabled = true\ngranted = [\"log\"]\nversion = 5\n",
    ] {
        fs::write(consent_path(&data, "demo"), text).unwrap();
        let c = load(&data, "demo").unwrap().consent;
        assert!(!c.enabled && c.granted.is_empty(), "{text:?}");
    }
    // Big files are not read.
    fs::write(
        consent_path(&data, "demo"),
        vec![b'#'; (MAX_CONSENT_FILE + 1) as usize],
    )
    .unwrap();
    assert!(!load(&data, "demo").unwrap().enabled());
}

#[test]
fn switching_choices_and_removing() {
    let data = TempDir::missing("patina");
    let k = key();
    install(
        &data,
        &v("1.0.0", &["log", "store"], &[], Some(&k)),
        &["log"],
        &[],
    )
    .unwrap();
    set_enabled(&data, "demo", false).unwrap();
    assert!(!load(&data, "demo").unwrap().enabled());
    assert!(
        !load(&data, "demo").unwrap().consent.grants("log"),
        "off grants nothing"
    );
    set_enabled(&data, "demo", true).unwrap();
    assert!(load(&data, "demo").unwrap().consent.grants("log"));
    let c = set_consent(&data, "demo", &set(&["log", "store"]), &set(&[])).unwrap();
    assert_eq!(c.granted, set(&["log", "store"]));
    assert!(matches!(
        set_consent(&data, "demo", &set(&["timer"]), &set(&[])),
        Err(InstallError::NotAsked(_))
    ));
    // Remove: package and consent go, the remembered key stays.
    remove(&data, "demo").unwrap();
    assert!(!plugins_dir(&data).join("demo").exists() && !consent_path(&data, "demo").exists());
    assert!(list(&data).0.is_empty());
    assert_eq!(
        read_keys(&data).unwrap().get("demo"),
        Some(sign::fingerprint(&k.verifying_key()).as_str())
    );
    let review = inspect(&v("1.0.0", &["log"], &[], Some(&key())), &data).unwrap();
    assert!(matches!(review.trust, Trust::Changed { .. }));
    assert_eq!(review.need, Need::Fresh);
    // Bad ids never reach the file system.
    for id in ["../demo", "", "a/b", "A", ".hidden"] {
        assert!(remove(&data, id).is_err(), "{id}");
        assert!(load(&data, id).is_err(), "{id}");
    }
}

#[test]
fn leftovers_of_an_interrupted_install_are_cleaned_and_odd_folders_reported() {
    let data = TempDir::missing("patina");
    install(
        &data,
        &v("1.0.0", &["log"], &[], Some(&key())),
        &["log"],
        &[],
    )
    .unwrap();
    let plugins = plugins_dir(&data);
    fs::create_dir(plugins.join(".tmp-demo-2147483646")).unwrap();
    fs::create_dir(plugins.join(".old-demo-2147483646")).unwrap();
    fs::create_dir(plugins.join("Not A Plugin")).unwrap();
    let (listed, problems) = list(&data);
    assert_eq!(listed.len(), 1);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(!plugins.join(".tmp-demo-2147483646").exists());
    assert!(!plugins.join(".old-demo-2147483646").exists());
}

#[test]
fn the_plugins_folder_as_a_link_loads_nothing() {
    let data = TempDir::missing("patina");
    fs::create_dir_all(&*data).unwrap();
    let elsewhere = data.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, plugins_dir(&data)).unwrap();
    let (listed, problems) = list(&data);
    assert!(listed.is_empty() && problems.len() == 1);
}

#[test]
fn a_new_plugin_does_not_inherit_the_data_of_an_earlier_one_of_the_name() {
    let data = TempDir::missing("patina");
    let k = key();
    // The folder of an earlier plugin was deleted outside Patina; its store and values stayed.
    let store = crate::plugin::store::dir(&data, "demo");
    fs::create_dir_all(&store).unwrap();
    fs::write(
        store.join(crate::plugin::store::FILE),
        b"{\"old\":\"secret\"}",
    )
    .unwrap();
    let values = crate::plugin::values::path(&data, "demo");
    fs::create_dir_all(values.parent().unwrap()).unwrap();
    fs::write(&values, b"interval = 7\n").unwrap();
    install(&data, &v("1.0.0", &["log"], &[], Some(&k)), &["log"], &[]).unwrap();
    assert!(!store.exists() && !values.exists());
    // An update of what is installed keeps its data.
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join(crate::plugin::store::FILE), b"{}").unwrap();
    install(&data, &v("1.0.1", &["log"], &[], Some(&k)), &["log"], &[]).unwrap();
    assert!(store.join(crate::plugin::store::FILE).exists());
}

#[test]
fn the_token_of_an_earlier_plugin_is_forgotten_for_a_package_nobody_vouches_for() {
    let with_token = |version: &str, k: Option<&SigningKey>| {
        let text = format!(
            "{}\n[[settings]]\nid = \"general\"\ntitle = \"s-general\"\n\n[[settings.items]]\nkey = \"token\"\ntitle = \"s-token\"\nkind = \"text\"\nsecret = true\ndefault = \"\"\n\n[l10n]\nfiles = [\"l10n/en.ftl\"]\n",
            manifest(version, &["dock.settings"], &[])
        );
        let files = std::collections::BTreeMap::from([
            (
                "plugin.wasm".to_owned(),
                crate::plugin::fixtures::component(),
            ),
            (
                "l10n/en.ftl".to_owned(),
                b"s-general = G\ns-token = T\n".to_vec(),
            ),
        ]);
        crate::plugin::archive::pack(&text, files, k)
            .unwrap()
            .to_bytes()
            .unwrap()
    };
    let data = TempDir::missing("patina");
    let k = key();
    let slots = |bytes: &[u8]| token_slots_to_forget(&inspect(bytes, &data).unwrap());
    // A first install of a signed plugin: the token is bound to the key, nothing to clear.
    let first = with_token("1.0.0", Some(&k));
    assert!(slots(&first).is_empty());
    install(&data, &first, &["dock.settings"], &[]).unwrap();
    assert!(
        slots(&with_token("1.0.1", Some(&k))).is_empty(),
        "the same key"
    );
    // Unsigned or another key: the saved token does not go with it.
    assert_eq!(slots(&with_token("1.0.2", None)), ["demo/token"]);
    assert_eq!(slots(&with_token("1.0.2", Some(&key()))), ["demo/token"]);
}
