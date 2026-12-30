// SPDX-License-Identifier: GPL-3.0-or-later
//! The Lua guest: the sandbox, the limits, the rights gate and the whole path through the
//! runtime. Scripts report through `patina.store` (the recording API keeps the values).

use std::sync::Arc;
use std::time::Duration;

use super::support::*;
use crate::guest::{dispatch, Guest};
use crate::lua::Files;
use crate::wit::patina::plugin::types::*;
use crate::{
    Allowed, Budget, Call, CallError, Gate, Gated, LoadError, LuaGuest, LuaPlugin, Reply, Runtime,
};

const WAIT: Duration = Duration::from_secs(60);
const SIZE: ViewSize = ViewSize {
    width: 300,
    height: 400,
};

fn files(main: &str) -> Files {
    Files::from([("main.lua".to_owned(), main.to_owned())])
}

fn budget() -> Budget {
    Budget {
        fuel: 100_000_000,
        ticks: 30,
        memory: 32 << 20,
    }
}

struct Fixture {
    api: Arc<Recorder>,
    guest: LuaGuest,
}

fn guest_with(
    files: Files,
    allowed: Allowed,
    gate: Arc<dyn crate::RightGate>,
    budget: Budget,
) -> Result<Fixture, LoadError> {
    let api = Arc::new(Recorder::default());
    let gated = Arc::new(Gated::new(pid("lua"), api.clone(), gate));
    LuaGuest::load(files, allowed, gated, budget).map(|guest| Fixture { api, guest })
}

fn guest(main: &str) -> Fixture {
    guest_with(files(main), Allowed::all(), allow(), budget()).unwrap()
}

fn command(f: &mut Fixture) -> Result<Reply, CallError> {
    dispatch(
        &mut f.guest,
        &Call::Command {
            id: "t".into(),
            args: vec![],
        },
    )
}

/// What `body` returns (a Lua chunk body with `return`), as text; or the error of the call.
fn eval(body: &str) -> Result<String, CallError> {
    eval_with(body, budget())
}

fn eval_with(body: &str, b: Budget) -> Result<String, CallError> {
    let main = format!(
        "function on_command()\n local function f()\n{body}\n end\n patina.store.set('r', tostring(f()))\nend"
    );
    let mut f = guest_with(files(&main), Allowed::all(), allow(), b).unwrap();
    command(&mut f)?;
    let kv = f.api.kv.lock().unwrap();
    Ok(String::from_utf8(kv.get("r").cloned().unwrap_or_default()).unwrap())
}

fn ok(body: &str) -> String {
    eval(body).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn a_script_runs_and_reports_through_the_store() {
    assert_eq!(ok("return 1 + 1"), "2");
    assert_eq!(ok("return ('x'):rep(3, '-')"), "x-x-x");
    assert_eq!(ok("return ('hello world'):find('o w')"), "5");
    assert_eq!(
        ok("return select('#', ('key=value'):match('(%w+)=(%w+)'))"),
        "2"
    );
    assert_eq!(ok("return ('a,b,c'):gsub(',', ';')"), "a;b;c");
    assert_eq!(ok("local t = {} for w in ('one two'):gmatch('%a+') do t[#t+1] = w end return table.concat(t, '|')"), "one|two");
}
