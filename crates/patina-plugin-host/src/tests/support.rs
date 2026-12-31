// SPDX-License-Identifier: GPL-3.0-or-later
//! Test guests and doubles: components written as WAT, a recording API, gates.

use std::sync::{Arc, Mutex};

use patina_ids::{PluginId, Right};
use wit_component::{embed_component_metadata, ComponentEncoder, StringEncoding};

use crate::api::HostApi;
use crate::gate::{Gate, Permit, RightGate};
use crate::wit::patina::plugin::net::{Request, Response};
use crate::wit::patina::plugin::types::{Contributions, Error, Level, PaneHost, Value};

/// The WIT package of the repository.
fn resolve() -> (wit_parser::Resolve, wit_parser::WorldId) {
    let mut r = wit_parser::Resolve::new();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../wit");
    let (pkg, _) = r.push_path(dir).expect("the WIT package parses");
    let world = r.select_world(pkg, Some("plugin")).expect("world plugin");
    (r, world)
}

/// Core functions of the world's exports with their flat signatures; `body` replaces the
/// default (return a pointer to zeroed memory: `Ok` with empty values).
const EXPORTS: &[(&str, &str)] = &[
    ("init", "(result i32)"),
    ("on-event", "(param i32 i32 i32 i64 i32 i32) (result i32)"),
    ("on-command", "(param i32 i32 i32 i32) (result i32)"),
    (
        "on-ui",
        "(param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)",
    ),
    ("view", "(param i32 i32 i32 i32) (result i32)"),
    ("pane", "(param i32 i32 i64 i32 i32) (result i32)"),
    ("marks", "(param i32 i32) (result i32)"),
    (
        "hover",
        "(param i32 i32 i32 i64 i32 i32 i32 i32 i32) (result i32)",
    ),
    (
        "settings-changed",
        "(param i32 i32 i32 i64 i32) (result i32)",
    ),
];

/// A component whose exports return `Ok`-shaped zeroed memory, except those in `bodies`
/// (`(export name, wat instructions leaving the result i32)`). `imports` is WAT import lines.
pub fn component(imports: &str, bodies: &[(&str, &str)]) -> Vec<u8> {
    let mut wat = String::from("(module\n");
    wat.push_str(imports);
    wat.push_str(
        r#"
  (memory (export "memory") 17)
  (global $bump (mut i32) (i32.const 4096))
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
    (local $p i32)
    (local.set $p (i32.and (i32.add (global.get $bump) (i32.sub (local.get 2) (i32.const 1)))
                           (i32.xor (i32.sub (local.get 2) (i32.const 1)) (i32.const -1))))
    (global.set $bump (i32.add (local.get $p) (local.get 3)))
    (local.get $p))
"#,
    );
    for (name, sig) in EXPORTS {
        let body = bodies
            .iter()
            .find(|(n, _)| n == name)
            .map_or("(i32.const 1024)", |(_, b)| *b);
        wat.push_str(&format!("  (func (export \"{name}\") {sig} {body})\n"));
    }
    wat.push_str(")\n");
    let mut core = wat::parse_str(&wat).expect("the WAT is valid");
    let (r, world) = resolve();
    embed_component_metadata(&mut core, &r, world, StringEncoding::UTF8).expect("metadata");
    ComponentEncoder::default()
        .module(&core)
        .expect("a core module")
        .validate(true)
        .encode()
        .expect("the component encodes")
}

/// The budget of a call as the product has it, but a minute of wall-clock time: a test that does
/// not test the time limit must not depend on the load of the machine (the fuel still ends a
/// runaway guest, the same on every machine).
pub fn unhurried() -> crate::Budget {
    crate::Budget {
        ticks: 600,
        ..crate::Budget::default()
    }
}

/// `view` that answers `unchanged`.
pub const VIEW_UNCHANGED: &str = "(i32.store8 (i32.const 1028) (i32.const 2)) (i32.const 1024)";

/// Every call of the API, as text.
#[derive(Default)]
pub struct Recorder {
    pub calls: Mutex<Vec<String>>,
    /// What `docks.register` got.
    pub registered: Mutex<Vec<Contributions>>,
    /// The plugin's key-value store.
    pub kv: Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
}

impl Recorder {
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn note(&self, p: &Permit, what: &str) {
        let res = p.resource().map(|r| format!("[{r}]")).unwrap_or_default();
        self.calls
            .lock()
            .unwrap()
            .push(format!("{what} {}{res}", p.right().0));
    }
}

macro_rules! ok_empty {
    ($($name:ident($($arg:ident: $t:ty),*) -> $ret:ty = $val:expr;)*) => {$(
        fn $name(&self, p: &Permit, $($arg: $t),*) -> $ret {
            $(let _ = &$arg;)*
            self.note(p, stringify!($name));
            $val
        }
    )*};
}

impl HostApi for Recorder {
    fn log(&self, p: &Permit, _level: Level, message: &str) {
        self.note(p, &format!("log {message}"));
    }
    fn fetch(&self, p: &Permit, _r: Request) -> Result<Response, Error> {
        self.note(p, "fetch");
        Ok(Response {
            status: 200,
            headers: vec![],
            body: vec![],
        })
    }
    ok_empty! {
        store_delete(key: &str) -> Result<bool, Error> = Ok(false);
        store_keys(prefix: &str) -> Result<Vec<String>, Error> = Ok(vec![]);
        secret_has(name: &str) -> Result<bool, Error> = Ok(true);
        pane_read_text(pane: u64, lines: u32) -> Result<String, Error> = Ok(String::new());
        pane_selection(pane: u64) -> Result<Option<String>, Error> = Ok(None);
        pane_cwd(pane: u64) -> Result<Option<String>, Error> = Ok(None);
        pane_send_text(pane: u64, text: &str) -> Result<(), Error> = Ok(());
        run_command(id: &str, args: &[(String, String)]) -> Result<(), Error> = Ok(());
        events_publish(name: &str, data: &str) -> Result<(), Error> = Ok(());
        toast(level: Level, text: &str) -> Result<(), Error> = Ok(());
        clipboard_write(text: &str) -> Result<(), Error> = Ok(());
        setting_get(key: &str) -> Result<Option<Value>, Error> = Ok(None);
        setting_set(key: &str, value: Value) -> Result<(), Error> = Ok(());
        refresh(id: &str) -> Result<(), Error> = Ok(());
        timer_start(id: &str, interval_ms: u32, repeat: bool) -> Result<(), Error> = Ok(());
        timer_cancel(id: &str) -> Result<(), Error> = Ok(());
        pane_host(pane: u64) -> Result<Option<PaneHost>, Error> = Ok(None);
        open_view(id: &str) -> Result<(), Error> = Ok(());
        files_open(id: &str, title: &str, extensions: &[String]) -> Result<(), Error> = Ok(());
        files_save(id: &str, title: &str, suggested: &str, data: &[u8]) -> Result<(), Error> = Ok(());
        files_take(id: &str) -> Result<Option<Vec<u8>>, Error> = Ok(None);
    }
    fn store_get(&self, p: &Permit, key: &str) -> Result<Option<Vec<u8>>, Error> {
        self.note(p, "store_get");
        Ok(self.kv.lock().unwrap().get(key).cloned())
    }
    fn store_set(&self, p: &Permit, key: &str, value: &[u8]) -> Result<(), Error> {
        self.note(p, "store_set");
        self.kv
            .lock()
            .unwrap()
            .insert(key.to_owned(), value.to_vec());
        Ok(())
    }
    fn register(&self, p: &Permit, c: Contributions) -> Result<(), Error> {
        self.note(p, "register");
        self.registered.lock().unwrap().push(c);
        Ok(())
    }
    fn store_clear(&self, p: &Permit) -> Result<(), Error> {
        self.note(p, "store_clear");
        Ok(())
    }
    fn secret_names(&self, p: &Permit) -> Result<Vec<String>, Error> {
        self.note(p, "secret_names");
        Ok(vec![])
    }
    fn events_subscribe(&self, p: &[Permit], kinds: &[String]) -> Result<(), Error> {
        for k in p {
            self.note(k, "events_subscribe");
        }
        let _ = kinds;
        Ok(())
    }
}

/// A gate with a fixed answer.
pub struct Fixed(pub Gate);

impl RightGate for Fixed {
    fn check(&self, _plugin: &PluginId, _right: &Right, _resource: Option<&str>) -> Gate {
        self.0.clone()
    }
}

pub fn deny() -> Arc<Fixed> {
    Arc::new(Fixed(Gate::Deny("test".into())))
}

pub fn allow() -> Arc<Fixed> {
    Arc::new(Fixed(Gate::Allow))
}

pub fn pid(s: &str) -> PluginId {
    PluginId(s.to_owned())
}
