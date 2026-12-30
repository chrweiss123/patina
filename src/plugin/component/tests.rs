// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::plugin::archive;
use crate::plugin::manifest;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The budget of a call as the product has it, but a minute of wall-clock time: a test that does
/// not test the time limit must not depend on the load of the machine (the fuel still ends a
/// runaway guest, the same on every machine).
pub fn unhurried() -> patina_plugin_host::Budget {
    patina_plugin_host::Budget {
        ticks: 600,
        ..patina_plugin_host::Budget::default()
    }
}

/// The example plugin `hello` of API 7, as its files are in the repository: its plugin.toml, its
/// l10n files and the component that `examples/plugins/build.sh` made.
pub fn hello() -> (String, BTreeMap<String, Vec<u8>>) {
    let dir = root().join("examples/plugins/hello");
    let text = std::fs::read_to_string(dir.join("plugin.toml")).unwrap();
    let files = BTreeMap::from([
        (
            "plugin.wasm".to_owned(),
            std::fs::read(root().join("testdata/plugins/hello7.wasm")).unwrap(),
        ),
        (
            "l10n/en.ftl".to_owned(),
            std::fs::read(dir.join("l10n/en.ftl")).unwrap(),
        ),
        (
            "l10n/de.ftl".to_owned(),
            std::fs::read(dir.join("l10n/de.ftl")).unwrap(),
        ),
    ]);
    (text, files)
}

#[test]
fn the_example_plugin_packs_and_its_component_stays_within_its_rights() {
    let (text, files) = hello();
    let package = archive::pack(&text, files, None).unwrap();
    check(&package.files["plugin.wasm"], &package.manifest).unwrap();
}

#[test]
fn an_import_without_its_right_is_named_with_the_right_that_opens_it() {
    let (text, files) = hello();
    let package = archive::pack(&text, files, None).unwrap();
    let wasm = &package.files["plugin.wasm"];
    for (without, import, opens) in [
        ("ui.toast", "toast", "ui.toast"),
        ("store", "store", "store"),
    ] {
        let mut m = package.manifest.clone();
        m.rights.retain(|r| r.id != without);
        let e = check(wasm, &m).unwrap_err();
        assert!(
            e.contains(&format!("patina:plugin/{import}")) && e.contains(opens),
            "{without}: {e}"
        );
    }
    // Docks open with any dock right: without all of them the component cannot register.
    let mut m = package.manifest.clone();
    m.rights.retain(|r| !r.id.starts_with("dock."));
    let e = check(wasm, &m).unwrap_err();
    assert!(
        e.contains("patina:plugin/docks") && e.contains("dock.sidebar"),
        "{e}"
    );
    // One dock right is enough to open the interface; each function still checks its own.
    let mut m = package.manifest.clone();
    m.rights
        .retain(|r| r.id == "ui.toast" || r.id == "store" || r.id == "dock.command");
    assert_eq!(check(wasm, &m), Ok(()));
    // A manifest that asks for nothing admits no import at all.
    m.rights.clear();
    assert!(check(wasm, &m).is_err());
}

#[test]
fn what_is_not_a_component_of_the_world_is_refused() {
    let (text, files) = hello();
    let m = archive::pack(&text, files, None).unwrap().manifest;
    // A core module, garbage, and a component that does not export the world.
    for bytes in [
        b"\0asm\x01\0\0\0".to_vec(),
        b"not wasm".to_vec(),
        Vec::new(),
    ] {
        assert!(check(&bytes, &m).is_err());
    }
    let empty = wat::parse_str("(component)").unwrap();
    assert!(check(&empty, &m).is_err());
    // WASI and any other import Patina does not offer: refused with the import named, whatever
    // the rights say.
    let wasi =
        wat::parse_str("(component (import \"wasi:clocks/wall-clock@0.2.0\" (instance)))").unwrap();
    let mut all = m.clone();
    all.rights = manifest::RIGHTS
        .iter()
        .map(|r| manifest::RightAsk {
            id: (*r).to_owned(),
            why: "x".into(),
        })
        .collect();
    let e = check(&wasi, &all).unwrap_err();
    assert!(
        e.contains("wasi:clocks/wall-clock") && e.contains("does not offer"),
        "{e}"
    );
    // The size limit of the host is the one of the package.
    assert_eq!(
        archive::MAX_COMPONENT,
        patina_plugin_host::limits::MAX_COMPONENT
    );
}

#[test]
fn lua_bytecode_and_binary_files_are_refused() {
    assert!(lua_precheck("main.lua", b"print('hi')").is_ok());
    assert!(lua_precheck("main.lua", b"\x1bLuaS\0")
        .unwrap_err()
        .contains("compiled"));
    assert!(lua_precheck("main.lua", b"a\0b")
        .unwrap_err()
        .contains("NUL"));
}
