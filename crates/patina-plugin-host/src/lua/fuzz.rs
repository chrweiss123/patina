// SPDX-License-Identifier: GPL-3.0-or-later
//! The entry of the fuzz target `lua_script_load` (built only with `--cfg fuzzing`): hostile
//! source text as `main.lua` of a plugin that holds every right. It must load or be refused,
//! and when it loads, its calls must end (by their answer or by a limit) without a panic.

use std::sync::Arc;
use std::time::{Duration, Instant};

use patina_ids::PluginId;

use super::{Files, LuaGuest};
use crate::api::HostApi;
use crate::gate::{Allowed, Gate, Gated, Permit, RightGate};
use crate::guest::{dispatch, Call};
use crate::wasm::Budget;
use crate::wit::patina::plugin::net::{Request, Response};
use crate::wit::patina::plugin::types::{Contributions, Error, Level, Value, ViewSize};

/// An API that answers everything with "nothing" (and keeps a store of one value).
struct Null;

macro_rules! nothing {
    ($($name:ident($($arg:ident: $t:ty),*) -> $ret:ty = $val:expr;)*) => {$(
        fn $name(&self, _p: &Permit, $($arg: $t),*) -> $ret {
            $(let _ = &$arg;)*
            $val
        }
    )*};
}

impl HostApi for Null {
    fn log(&self, _p: &Permit, _level: Level, _message: &str) {}
    fn fetch(&self, _p: &Permit, _r: Request) -> Result<Response, Error> {
        Ok(Response {
            status: 200,
            headers: vec![],
            body: b"{}".to_vec(),
        })
    }
    nothing! {
        store_get(key: &str) -> Result<Option<Vec<u8>>, Error> = Ok(Some(b"x".to_vec()));
        store_set(key: &str, value: &[u8]) -> Result<(), Error> = Ok(());
        store_delete(key: &str) -> Result<bool, Error> = Ok(false);
        store_keys(prefix: &str) -> Result<Vec<String>, Error> = Ok(vec![]);
        store_clear() -> Result<(), Error> = Ok(());
        secret_has(name: &str) -> Result<bool, Error> = Ok(true);
        secret_names() -> Result<Vec<String>, Error> = Ok(vec![]);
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
        timer_start(id: &str, interval_ms: u32, repeat: bool) -> Result<(), Error> = Ok(());
        timer_cancel(id: &str) -> Result<(), Error> = Ok(());
        register(contributions: Contributions) -> Result<(), Error> = Ok(());
        refresh(id: &str) -> Result<(), Error> = Ok(());
    }
    fn events_subscribe(&self, _p: &[Permit], _kinds: &[String]) -> Result<(), Error> {
        Ok(())
    }
}

struct Everything;

impl RightGate for Everything {
    fn check(
        &self,
        _plugin: &PluginId,
        _right: &patina_ids::Right,
        _resource: Option<&str>,
    ) -> Gate {
        Gate::Allow
    }
}

/// The fuzz entry: the input is `main.lua` (as lossy text,
/// so that the parser sees every byte sequence a text file can hold).
pub fn script(data: &[u8]) {
    let main = String::from_utf8_lossy(data).into_owned();
    let files = Files::from([("main.lua".to_owned(), main)]);
    let gated = Arc::new(Gated::new(
        PluginId("fuzz".to_owned()),
        Arc::new(Null),
        Arc::new(Everything),
    ));
    let budget = Budget {
        fuel: 300_000,
        ticks: 5,
        memory: 8 << 20,
    };
    let Ok(mut guest) = LuaGuest::load(files, Allowed::all(), gated, budget) else {
        return;
    };
    let size = ViewSize {
        width: 300,
        height: 200,
    };
    let start = Instant::now();
    for call in [
        Call::Init,
        Call::Command {
            id: "c".into(),
            args: vec![("k".into(), "v".into())],
        },
        Call::View {
            id: "v".into(),
            size,
        },
        Call::Marks("some text 10.0.0.1".into()),
    ] {
        let _ = dispatch(&mut guest, &call);
    }
    // Four calls, each a few hundred milliseconds at most; a hang is the bug this finds.
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "the calls took {:?}",
        start.elapsed()
    );
}
