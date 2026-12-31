// SPDX-License-Identifier: GPL-3.0-or-later
//! The example plugins of examples/plugins against the app's own checks: plugin.toml parses,
//! the package packs and passes `check_package` (imports against rights, message ids), and what
//! `init` registers is what plugin.toml declares (`check_registration`, settings pages included).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use patina_ids::{PluginId, Right};
use patina_plugin_host::wit::patina::plugin::net::{Request, Response};
use patina_plugin_host::wit::patina::plugin::types::*;
use patina_plugin_host::{
    api::HostApi, Allowed, Call, Gate, LuaPlugin, Permit, Reply, RightGate, Runtime, WasmPlugin,
};

use super::component::tests::unhurried;
use super::manifest::{self, Entry, Manifest};
use super::registration::check_registration;
use super::{archive, tool};

const WAIT: Duration = Duration::from_secs(900);

#[derive(Default)]
struct Api {
    registered: Mutex<Vec<Contributions>>,
}

fn ok<T: Default>() -> Result<T, Error> {
    Ok(T::default())
}

impl HostApi for Api {
    fn log(&self, _: &Permit, _: Level, _: &str) {}
    fn fetch(&self, _: &Permit, _: Request) -> Result<Response, Error> {
        Err(Error {
            code: ErrorCode::Unavailable,
            message: "no network".into(),
        })
    }
    fn store_get(&self, _: &Permit, _: &str) -> Result<Option<Vec<u8>>, Error> {
        ok()
    }
    fn store_set(&self, _: &Permit, _: &str, _: &[u8]) -> Result<(), Error> {
        ok()
    }
    fn store_delete(&self, _: &Permit, _: &str) -> Result<bool, Error> {
        ok()
    }
    fn store_keys(&self, _: &Permit, _: &str) -> Result<Vec<String>, Error> {
        ok()
    }
    fn store_clear(&self, _: &Permit) -> Result<(), Error> {
        ok()
    }
    fn secret_has(&self, _: &Permit, _: &str) -> Result<bool, Error> {
        ok()
    }
    fn secret_names(&self, _: &Permit) -> Result<Vec<String>, Error> {
        ok()
    }
    fn pane_read_text(&self, _: &Permit, _: u64, _: u32) -> Result<String, Error> {
        ok()
    }
    fn pane_selection(&self, _: &Permit, _: u64) -> Result<Option<String>, Error> {
        ok()
    }
    fn pane_cwd(&self, _: &Permit, _: u64) -> Result<Option<String>, Error> {
        ok()
    }
    fn pane_send_text(&self, _: &Permit, _: u64, _: &str) -> Result<(), Error> {
        ok()
    }
    fn run_command(&self, _: &Permit, _: &str, _: &[(String, String)]) -> Result<(), Error> {
        ok()
    }
    fn events_subscribe(&self, _: &[Permit], _: &[String]) -> Result<(), Error> {
        ok()
    }
    fn events_publish(&self, _: &Permit, _: &str, _: &str) -> Result<(), Error> {
        ok()
    }
    fn toast(&self, _: &Permit, _: Level, _: &str) -> Result<(), Error> {
        ok()
    }
    fn clipboard_write(&self, _: &Permit, _: &str) -> Result<(), Error> {
        ok()
    }
    fn setting_get(&self, _: &Permit, _: &str) -> Result<Option<Value>, Error> {
        ok()
    }
    fn setting_set(&self, _: &Permit, _: &str, _: Value) -> Result<(), Error> {
        ok()
    }
    fn timer_start(&self, _: &Permit, _: &str, _: u32, _: bool) -> Result<(), Error> {
        ok()
    }
    fn timer_cancel(&self, _: &Permit, _: &str) -> Result<(), Error> {
        ok()
    }
    fn register(&self, _: &Permit, c: Contributions) -> Result<(), Error> {
        self.registered.lock().unwrap().push(c);
        Ok(())
    }
    fn refresh(&self, _: &Permit, _: &str) -> Result<(), Error> {
        ok()
    }
}

struct Allow;
impl RightGate for Allow {
    fn check(&self, _: &PluginId, _: &Right, _: Option<&str>) -> Gate {
        Gate::Allow
    }
}

fn folder(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples/plugins")
        .join(name)
}

fn manifest_of(name: &str) -> (String, Manifest) {
    let text = std::fs::read_to_string(folder(name).join("plugin.toml")).unwrap();
    let m = manifest::parse(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
    (text, m)
}

/// The package of an example: its files from the folder, the component from `wasm`.
fn package_files(name: &str, m: &Manifest, wasm: Option<Vec<u8>>) -> BTreeMap<String, Vec<u8>> {
    m.files()
        .into_iter()
        .map(|f| {
            let bytes = match (&m.entry, &wasm) {
                (Entry::Component(c), Some(w)) if *c == f => w.clone(),
                _ => std::fs::read(folder(name).join(&f)).unwrap(),
            };
            (f, bytes)
        })
        .collect()
}

fn rights(m: &Manifest) -> Vec<Right> {
    m.rights.iter().map(|r| Right(r.id.clone())).collect()
}

fn wasm(name: &str) -> Vec<u8> {
    let dir = std::env::var_os("PATINA_EXAMPLES_WASM").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/ex-wasm"),
        PathBuf::from,
    );
    std::fs::read(dir.join(format!("{name}.wasm"))).unwrap()
}

fn check(name: &str, wasm_bytes: Option<Vec<u8>>) {
    let (text, m) = manifest_of(name);
    let files = package_files(name, &m, wasm_bytes.clone());
    // Package, sign-less: the same checks `patina --plugin-tool pack` and `verify` run.
    let package = archive::pack(&text, files.clone(), None).unwrap();
    let report = tool::check_package(&package);
    assert!(report.problems.is_empty(), "{name}: {:?}", report.problems);
    // Run `init` and compare.
    let api = Arc::new(Api::default());
    let rt = Runtime::start().unwrap();
    let id = PluginId(name.to_owned());
    let allowed = Allowed::from_rights(&rights(&m));
    match &m.entry {
        Entry::Component(_) => rt
            .load_wasm(
                &id,
                WasmPlugin {
                    bytes: wasm_bytes.unwrap(),
                    allowed,
                    api: api.clone(),
                    gate: Arc::new(Allow),
                    budget: unhurried(),
                },
                WAIT,
            )
            .unwrap(),
        Entry::Script(main) => rt
            .load_lua(
                &id,
                LuaPlugin {
                    files: BTreeMap::from([(
                        main.clone(),
                        String::from_utf8(files[main].clone()).unwrap(),
                    )]),
                    allowed,
                    api: api.clone(),
                    gate: Arc::new(Allow),
                    budget: unhurried(),
                },
                WAIT,
            )
            .unwrap(),
    }
    assert_eq!(rt.call(&id, Call::Init, WAIT), Ok(Reply::Done));
    let c = api.registered.lock().unwrap().remove(0);
    if let Err(problems) = check_registration(&m, &c) {
        panic!("{name}: {}", problems.join("\n"));
    }
}

#[test]
fn ip_marks() {
    check("ip-marks", None);
}

#[test]
fn board_71() {
    check("board-71", None);
}

#[test]
#[ignore]
fn alarm_list() {
    check("alarm-list", Some(wasm("alarm-list")));
}

#[test]
#[ignore]
fn status_counter() {
    check("status-counter", Some(wasm("status-counter")));
}
