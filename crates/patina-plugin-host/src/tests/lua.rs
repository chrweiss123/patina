// SPDX-License-Identifier: GPL-3.0-or-later
//! The Lua guest: the sandbox, the limits, the rights gate and the whole path through the
//! runtime. Scripts report through `patina.store` (the recording API keeps the values).

use std::sync::Arc;
use std::time::Duration;

use super::support::*;
use crate::guest::dispatch;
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
        ticks: 600,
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

fn command(g: &mut LuaGuest) -> Result<Reply, CallError> {
    dispatch(
        g,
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
    command(&mut f.guest)?;
    let kv = f.api.kv.lock().unwrap();
    Ok(String::from_utf8(kv.get("r").cloned().unwrap_or_default()).unwrap())
}

/// [`eval`] with a wall-clock limit that a slow, busy machine does not reach: for the tests that
/// wait for the step budget of a host function (a count, not a time) to end the call.
fn patient(body: &str) -> Result<String, CallError> {
    eval_with(
        body,
        Budget {
            ticks: 1200,
            ..budget()
        },
    )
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

fn assert_nil(expr: &str) {
    assert_eq!(
        ok(&format!("return {expr} == nil")),
        "true",
        "{expr} is still there"
    );
}

// ---------------------------------------------------------------------------------------------
// The sandbox
// ---------------------------------------------------------------------------------------------

#[test]
fn every_removed_global_is_nil() {
    for g in [
        "io",
        "os",
        "debug",
        "package",
        "dofile",
        "loadfile",
        "loadstring",
        "print",
        "warn",
        "collectgarbage",
        "coroutine",
        "getfenv",
        "setfenv",
        "module",
        "arg",
        "jit",
        "ffi",
        "string.dump",
        "string.pack",
        "string.unpack",
        "string.packsize",
        "math.random",
        "math.randomseed",
        "newproxy",
        "gcinfo",
        "unpack",
    ] {
        assert_nil(g);
    }
}

#[test]
fn the_real_globals_are_not_reachable() {
    // The script's `_G` is its own table, not the state's globals; the string metatable only
    // leads to the (cleaned) string table.
    assert_eq!(ok("return _G._G == _G"), "true");
    assert_eq!(ok("return getmetatable('').__index == string"), "true");
    assert_eq!(ok("return getmetatable('').__index.dump"), "nil");
    assert_eq!(ok("return getmetatable(_G)"), "nil");
    assert_eq!(
        ok("local n = 0 for _ in pairs(_G) do n = n + 1 end return n < 40"),
        "true"
    );
    // Nothing found through `string` leads to the C functions of the pattern library.
    assert_eq!(
        ok("return tostring(string.find):find('builtin') == nil"),
        "true"
    );
}

#[test]
fn load_takes_text_only() {
    assert_eq!(ok("return load('return 1 + 1')()"), "2");
    // The loaded chunk lives in the script's world.
    assert_eq!(ok("return load('return io')()"), "nil");
    assert_eq!(
        ok("local f, e = load('\\27Lua\\84\\0') return f == nil and e ~= nil"),
        "true"
    );
    assert_eq!(
        ok("local f, e = load(function() return nil end) return f == nil"),
        "true"
    );
    assert_eq!(
        ok("local f, e = load('return +') return f == nil and e ~= nil"),
        "true"
    );
    // An environment may be given, as in Lua.
    assert_eq!(ok("return load('return x', 'c', 't', {x = 7})()"), "7");
    // A chunk over the limit is refused, not parsed.
    assert_eq!(
        ok("local f, e = load(('x = 1\\n'):rep(400000)) return f == nil and e"),
        "the chunk is too long"
    );
}

#[test]
fn require_reads_only_the_plugins_own_files() {
    let mut f =
        files("function on_command() patina.store.set('r', require('util.text').twice('ab')) end");
    f.insert(
        "util/text.lua".into(),
        "local M = {} function M.twice(s) return s .. s end return M".into(),
    );
    f.insert("loop.lua".into(), "return require('loop')".into());
    let mut g = guest_with(f, Allowed::all(), allow(), budget()).unwrap();
    command(&mut g.guest).unwrap();
    assert_eq!(g.api.kv.lock().unwrap()["r"], b"abab");

    for name in [
        "../secret",
        "/etc/passwd",
        "a//b",
        ".hidden",
        "Upper",
        "util.text.lua",
        "io",
        "x\\0y",
    ] {
        let r = eval(&format!("return require({name:?})")).unwrap_err();
        assert!(matches!(r, CallError::Trap(_)), "{name}: {r:?}");
    }
    // A module that requires itself is a loop, not a hang.
    let mut f = files("function on_command() require('loop') end");
    f.insert("loop.lua".into(), "return require('loop')".into());
    let mut g = guest_with(f, Allowed::all(), allow(), budget()).unwrap();
    assert!(matches!(command(&mut g.guest), Err(CallError::Trap(m)) if m.contains("loop")));
}

#[test]
fn nothing_survives_a_call() {
    let mut g = guest(
        "function on_command(id, a)
           if a.second then
             patina.store.set('r', tostring(leak) .. tostring(('').dump) .. tostring(table.marker))
           else
             leak = 'x'
             rawset(_G, 'leak2', 'y')
             string.dump = function() end
             table.marker = 'm'
             getmetatable('').__index = nil
           end
         end",
    );
    command(&mut g.guest).unwrap();
    dispatch(
        &mut g.guest,
        &Call::Command {
            id: "t".into(),
            args: vec![("second".into(), "1".into())],
        },
    )
    .unwrap();
    assert_eq!(g.api.kv.lock().unwrap()["r"], b"nilnilnil");
}

#[test]
fn a_finalizer_cannot_be_set() {
    // A finalizer runs with the hook off: it could never be stopped.
    let r =
        eval("setmetatable({}, {__gc = function() while true do end end}) return 1").unwrap_err();
    assert!(
        matches!(&r, CallError::Trap(m) if m.contains("__gc")),
        "{r:?}"
    );
}

#[test]
fn the_error_of_a_script_is_a_trap_or_its_own_table() {
    let r = eval("error('boom')").unwrap_err();
    assert!(
        matches!(&r, CallError::Trap(m) if m.contains("boom")),
        "{r:?}"
    );
    let r = eval("local x = nil return x.y").unwrap_err();
    assert!(matches!(r, CallError::Trap(_)));
    let r = eval("error({code = 'not-found', message = 'no such thing'})").unwrap_err();
    assert_eq!(
        r,
        CallError::Plugin(Error {
            code: ErrorCode::NotFound,
            message: "no such thing".into()
        })
    );
    // An error table with a code that is no code of the file is a failure.
    let r = eval("error({code = 'weird', message = 'm'})").unwrap_err();
    assert!(matches!(r, CallError::Plugin(e) if e.code == ErrorCode::Failed));
}

// ---------------------------------------------------------------------------------------------
// The limits
// ---------------------------------------------------------------------------------------------

#[test]
fn an_infinite_loop_ends_by_fuel() {
    let b = Budget {
        fuel: 5_000_000,
        ticks: 600,
        memory: 32 << 20,
    };
    assert_eq!(
        eval_with("while true do end", b).unwrap_err(),
        CallError::OutOfFuel
    );
}

#[test]
fn an_infinite_loop_ends_by_the_clock() {
    let b = Budget {
        fuel: u64::MAX / 2,
        ticks: 3,
        memory: 32 << 20,
    };
    assert_eq!(
        eval_with("while true do end", b).unwrap_err(),
        CallError::TimeLimit
    );
}

#[test]
fn a_limit_cannot_be_caught_by_pcall() {
    let b = Budget {
        fuel: 5_000_000,
        ticks: 600,
        memory: 32 << 20,
    };
    for body in [
        // The loop inside is stopped; the one around it must not go on.
        "while true do pcall(function() while true do end end) end",
        "while true do local ok = pcall(function() while true do end end) end",
        "while true do xpcall(function() while true do end end, function() end) end",
        // The handler of xpcall runs while the call is dead.
        "xpcall(function() while true do end end, function(e) while true do end end) return 1",
        // Nested.
        "return pcall(pcall, pcall, function() while true do end end)",
        // A script that tries to carry on after the catch.
        "pcall(function() while true do end end) patina.store.set('after', '1') return 1",
    ] {
        eprintln!("BODY {body}");
        let mut f = guest_with(
            files(&format!(
                "function on_command() local function f() {body} end f() end"
            )),
            Allowed::all(),
            allow(),
            b,
        )
        .unwrap();
        assert_eq!(
            command(&mut f.guest).unwrap_err(),
            CallError::OutOfFuel,
            "{body}"
        );
        assert!(f.api.kv.lock().unwrap().get("after").is_none(), "{body}");
    }
}

#[test]
fn memory_is_limited_and_the_error_cannot_be_caught() {
    let b = Budget {
        fuel: u64::MAX / 2,
        ticks: 600,
        memory: 8 << 20,
    };
    for body in [
        "local t = {} for i = 1, 1e9 do t[i] = i end",
        "local s = 'x' while true do s = s .. s end",
        "local t = {} while true do t[#t + 1] = ('x'):rep(100000) end",
        "return ('x'):rep(1e9)",
        "return table.concat(setmetatable({}, {__index = function() return ('x'):rep(1e6) end}), '', 1, 1e6)",
    ] {
        let r = eval_with(body, b).unwrap_err();
        assert!(
            matches!(r, CallError::OutOfMemory | CallError::Trap(_)),
            "{body}: {r:?}"
        );
    }
    // Out of memory is out of memory even when the script catches it and goes on.
    let mut f = guest_with(
        files(
            "function on_command()
               local ok = pcall(function() local t = {} while true do t[#t + 1] = ('x'):rep(100000) end end)
               patina.store.set('after', '1')
             end",
        ),
        Allowed::all(),
        allow(),
        b,
    )
    .unwrap();
    assert_eq!(command(&mut f.guest).unwrap_err(), CallError::OutOfMemory);
    assert!(f.api.kv.lock().unwrap().get("after").is_none());
}

#[test]
fn big_strings_are_refused_before_they_are_made() {
    let r = eval("return ('x'):rep(1e10)").unwrap_err();
    assert!(matches!(r, CallError::Trap(m) if m.contains("too large")));
    let r = eval("return ('x'):rep(17 * 1024 * 1024)").unwrap_err();
    assert!(matches!(r, CallError::Trap(m) if m.contains("too large")));
    assert_eq!(ok("return #('x'):rep(1000, ',')"), "1999");
    let r =
        eval("local y = ('y'):rep(9 * 1024 * 1024) return #('x x x'):gsub('x', y)").unwrap_err();
    assert!(
        matches!(&r, CallError::Trap(m) if m.contains("too large")),
        "{r:?}"
    );
    let r = eval("return #string.format('%99999d', 1)");
    assert!(r.is_err());
}

#[test]
fn deep_recursion_is_an_error_not_a_crash() {
    // With the memory of the product the stack limit of Lua comes first; with a small one the
    // memory limit does.
    let big = Budget {
        memory: 128 << 20,
        ..budget()
    };
    let r = eval_with(
        "local function f(n) return 1 + f(n + 1) end return f(1)",
        big,
    )
    .unwrap_err();
    assert!(
        matches!(&r, CallError::Trap(m) if m.contains("stack overflow")),
        "{r:?}"
    );
    assert_eq!(
        eval_with(
            "local function f(n) return 1 + f(n + 1) end local ok, e = pcall(f, 1) return ok",
            big
        )
        .unwrap(),
        "false"
    );
    let r = eval("local function f(n) return 1 + f(n + 1) end return f(1)").unwrap_err();
    assert!(
        matches!(r, CallError::OutOfMemory | CallError::Trap(_)),
        "{r:?}"
    );
    // Through metamethods and C functions (the C stack).
    let r = eval("local t = setmetatable({}, {}) getmetatable(t).__index = function(t, k) return t[k] end return t.x")
        .unwrap_err();
    assert!(matches!(r, CallError::Trap(_)), "{r:?}");
    let r = eval(
        "local function f() return tostring(setmetatable({}, {__tostring = f})) end return f()",
    )
    .unwrap_err();
    assert!(matches!(r, CallError::Trap(_)), "{r:?}");
    // A deeply nested source is refused by the parser.
    let src = format!("return {}1{}", "(".repeat(100_000), ")".repeat(100_000));
    let r = eval(&format!("local f, e = load({src:?}) return f == nil")).unwrap();
    assert_eq!(r, "true");
}

#[test]
fn coroutines_are_not_there() {
    assert_nil("coroutine");
}

#[test]
fn patterns_end_by_their_budget() {
    // The classic: it would run for years in the C library.
    let r = patient("return ('a'):rep(1e6):find('.-.-.-b')").unwrap_err();
    assert!(
        matches!(&r, CallError::Trap(m) if m.contains("too complex")),
        "{r:?}"
    );
    for body in [
        "return (('a'):rep(200000)):find('a*a*a*a*b')",
        "return (('a'):rep(200000)):match('.*.*.*.*x')",
        "return ('a'):rep(3e5):gsub('.-.-.-b', 'x')",
        "for w in (('a'):rep(1e6)):gmatch('.-.-.-b') do end",
    ] {
        let r = patient(body).unwrap_err();
        assert!(
            matches!(&r, CallError::Trap(m) if m.contains("complex")),
            "{body}: {r:?}"
        );
    }
    // Caught and tried again, the budget of the whole call is what ends it.
    let b = Budget {
        fuel: 200_000_000,
        ticks: 600,
        memory: 64 << 20,
    };
    let r = eval_with(
        "local s = ('a'):rep(1e6) while true do pcall(string.find, s, '.-.-.-b') end",
        b,
    )
    .unwrap_err();
    assert_eq!(r, CallError::OutOfFuel);
    // And a long pattern job is stopped by the clock.
    let b = Budget {
        fuel: u64::MAX / 2,
        ticks: 2,
        memory: 64 << 20,
    };
    let r = eval_with(
        "local s = ('a'):rep(1e6) while true do pcall(string.find, s, '.-.-.-b') end",
        b,
    )
    .unwrap_err();
    assert_eq!(r, CallError::TimeLimit);
}

#[test]
fn patterns_work_like_lua() {
    assert_eq!(ok("return ('THE (quick) fox'):find('%((%a+)%)')"), "5");
    assert_eq!(
        ok("return select(3, ('THE (quick) fox'):find('%((%a+)%)'))"),
        "quick"
    );
    assert_eq!(ok("return ('  trim  '):match('^%s*(.-)%s*$')"), "trim");
    assert_eq!(
        ok("return ('hello'):gsub('l+', function(m) return '<' .. m .. '>' end)"),
        "he<ll>o"
    );
    assert_eq!(
        ok("return ('$name is $age'):gsub('%$(%w+)', {name = 'Ann', age = 30})"),
        "Ann is 30"
    );
    assert_eq!(ok("return ('abc'):gsub('', '-')"), "-a-b-c-");
    assert_eq!(ok("return ('abc'):gsub('%w', '%0%0', 2)"), "aabbc");
    assert_eq!(ok("return ('x'):gsub('x', '%1')"), "x");
    assert_eq!(ok("return ('f(a(b)c)d'):match('%b()')"), "(a(b)c)");
    assert_eq!(ok("return ('a.b'):find('.', 1, true)"), "2");
    assert_eq!(ok("return ('abc'):find('b', -1)"), "nil");
    assert_eq!(ok("return ('abc'):find('')"), "1");
    assert_eq!(ok("return ('abc'):find('', 10)"), "nil");
    assert_eq!(
        ok("return ('k=v; k2=v2'):gsub('(%w+)=(%w+)', '%2=%1')"),
        "v=k; v2=k2"
    );
    assert_eq!(
        ok("local n = 0 for a, b in ('k=v, x=y'):gmatch('(%w+)=(%w+)') do n = n + 1 end return n"),
        "2"
    );
    assert_eq!(ok("return ('()'):find('()', 1)"), "1");
    // Errors of a malformed pattern are errors of the script, not crashes.
    for p in ["[a", "%", "(", "%b", "%f", "(()", "[%"] {
        let r = eval(&format!("return ('abc'):find({p:?})")).unwrap_err();
        assert!(matches!(r, CallError::Trap(_)), "{p}");
    }
}

#[test]
fn the_table_functions_run_under_the_budget() {
    assert_eq!(ok("local t = {1, 2, 3} table.insert(t, 4) table.insert(t, 1, 0) return table.concat(t, ',')"), "0,1,2,3,4");
    assert_eq!(ok("local t = {1, 2, 3} local x = table.remove(t, 1) return x .. ':' .. table.concat(t, ',')"), "1:2,3");
    assert_eq!(
        ok("local t = {1, 2, 3} return table.remove(t) .. ':' .. #t"),
        "3:2"
    );
    assert_eq!(
        ok("local t = table.move({1, 2, 3}, 1, 3, 2) return table.concat(t, ',')"),
        "1,1,2,3"
    );
    assert_eq!(
        ok("local t = {3, 1, 2} table.sort(t) return table.concat(t, ',')"),
        "1,2,3"
    );
    // A table that claims to be huge cannot keep the host in a C loop.
    let b = Budget {
        fuel: 5_000_000,
        ticks: 600,
        memory: 32 << 20,
    };
    let r = eval_with(
        "local t = setmetatable({}, {__len = function() return 1e12 end}) table.insert(t, 1, 'x')",
        b,
    )
    .unwrap_err();
    assert_eq!(r, CallError::OutOfFuel);
    let r = eval("local t = setmetatable({}, {__len = function() return 1e12 end}) table.sort(t)")
        .unwrap_err();
    assert!(
        matches!(&r, CallError::Trap(m) if m.contains("too long")),
        "{r:?}"
    );
    let r = eval("table.move({}, 1, 1e12, 1)").unwrap_err();
    assert!(
        matches!(&r, CallError::Trap(m) if m.contains("too many")),
        "{r:?}"
    );
    assert!(eval("table.unpack({}, 1, 1e18)").is_err());
}

#[test]
fn a_script_that_fails_to_parse_is_not_loaded() {
    for (main, what) in [
        ("function (", "syntax"),
        ("x = ", "syntax"),
        ("\u{1b}Lua\u{54}\0\u{19}\u{93}\r\n\u{1a}\n", "bytecode"),
    ] {
        let r = guest_with(files(main), Allowed::all(), allow(), budget());
        assert!(matches!(r, Err(LoadError::Invalid(_))), "{what}");
    }
    let r = guest_with(Files::new(), Allowed::all(), allow(), budget());
    assert!(matches!(r, Err(LoadError::Invalid(m)) if m.contains("main.lua")));
    let mut f = files("x = 1");
    f.insert("../evil.lua".into(), "x = 1".into());
    assert!(matches!(
        guest_with(f, Allowed::all(), allow(), budget()),
        Err(LoadError::Invalid(_))
    ));
    let mut f = files("x = 1");
    f.insert(
        "big.lua".into(),
        "-".repeat(crate::limits::MAX_LUA_FILE + 1),
    );
    assert!(matches!(
        guest_with(f, Allowed::all(), allow(), budget()),
        Err(LoadError::TooLarge)
    ));
}

// ---------------------------------------------------------------------------------------------
// The rights gate: the script reaches the host only through `Gated`
// ---------------------------------------------------------------------------------------------

/// Every function of `patina.*` once, the code of the error (or `ok`) of each, in a table that
/// the script reports as the message of an error of its own.
const TRY_ALL: &str = "
local out = {}
local function try(name, f, ...)
  local ok, e = pcall(f, ...)
  out[#out + 1] = name .. '=' .. (ok and 'ok' or (type(e) == 'table' and e.code or 'trap:' .. tostring(e)))
end
local function all()
  try('log', patina.log.info, 'x')
  try('fetch', patina.net.fetch, {target = 't', path = '/x'})
  try('store.get', patina.store.get, 'k')
  try('store.set', patina.store.set, 'k', 'v')
  try('store.delete', patina.store.delete, 'k')
  try('store.keys', patina.store.keys, '')
  try('store.clear', patina.store.clear)
  try('secrets.has', patina.secrets.has, 's')
  try('secrets.names', patina.secrets.names)
  try('panes.read_text', patina.panes.read_text, 1, 10)
  try('panes.selection', patina.panes.selection, 1)
  try('panes.cwd', patina.panes.cwd, 1)
  try('panes.send_text', patina.panes.send_text, 1, 'ls')
  try('commands.run', patina.commands.run, 'app.quit', {a = '1'})
  try('events.subscribe', patina.events.subscribe, {'pane.opened'})
  try('events.publish', patina.events.publish, 'n', 'd')
  try('toast', patina.toast.show, 'info', 'hi')
  try('clipboard', patina.clipboard.write, 'text')
  try('settings.get', patina.settings.get, 'k')
  try('settings.set', patina.settings.set, 'k', 1)
  try('timer.start', patina.timer.start, 't', 5000)
  try('timer.cancel', patina.timer.cancel, 't')
  try('register', patina.docks.register, {views = {{id = 'v', title = 'V'}}})
  try('refresh', patina.docks.refresh, 'v')
  error({code = 'failed', message = table.concat(out, ' ')})
end
";

fn report(
    gate: Arc<dyn crate::RightGate>,
    allowed: Allowed,
) -> (Arc<Recorder>, Vec<(String, String)>) {
    let main = format!("{TRY_ALL}\nfunction init() all() end");
    let mut f = guest_with(files(&main), allowed, gate, budget()).unwrap();
    let r = dispatch(&mut f.guest, &Call::Init).unwrap_err();
    let CallError::Plugin(e) = r else {
        panic!("{r:?}")
    };
    let pairs = e
        .message
        .split(' ')
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap();
            (k.to_owned(), v.to_owned())
        })
        .collect();
    (f.api, pairs)
}

#[test]
fn a_gate_that_denies_everything_stops_every_call() {
    let (api, results) = report(deny(), Allowed::all());
    assert_eq!(results.len(), 24);
    for (name, code) in &results {
        // A log line is dropped quietly, as for WebAssembly; everything else is `denied`.
        let want = if name == "log" { "ok" } else { "denied" };
        assert_eq!(code, want, "{name}");
    }
    assert_eq!(api.calls(), Vec::<String>::new(), "the API saw a call");
}

#[test]
fn a_gate_that_asks_makes_every_call_wait_for_the_user() {
    let (api, results) = report(Arc::new(Fixed(Gate::Ask)), Allowed::all());
    for (name, code) in &results {
        let want = if name == "log" {
            "ok"
        } else {
            "needs-approval"
        };
        assert_eq!(code, want, "{name}");
    }
    assert!(api.calls().is_empty());
}

#[test]
fn only_what_the_gate_allows_reaches_the_api() {
    struct OnlyStore;
    impl crate::RightGate for OnlyStore {
        fn check(
            &self,
            _: &patina_ids::PluginId,
            right: &patina_ids::Right,
            _: Option<&str>,
        ) -> Gate {
            if right.0 == "store" {
                Gate::Allow
            } else {
                Gate::Deny("not granted".into())
            }
        }
    }
    let (api, results) = report(Arc::new(OnlyStore), Allowed::all());
    for (name, code) in &results {
        let allowed = name.starts_with("store.");
        assert_eq!(code == "ok", allowed || name == "log", "{name}={code}");
    }
    let calls = api.calls();
    assert_eq!(calls.len(), 5, "{calls:?}");
    assert!(calls.iter().all(|c| c.contains(" store")), "{calls:?}");
}

#[test]
fn an_interface_without_a_right_in_the_manifest_is_refused_by_name() {
    // A plugin that asked for `store` only: `patina.net` is a clear error where a component
    // would not even load; `patina.json`-like names that do not exist are nil.
    let allowed = Allowed::from_rights(&[patina_ids::Right("store".into())]);
    let main = "function on_command()
        local ok, e = pcall(function() return patina.net end)
        patina.store.set('r', tostring(ok) .. ':' .. tostring(e.code) .. ':' .. tostring(patina.nothing))
        patina.store.set('m', e.message)
    end";
    let mut f = guest_with(files(main), allowed, allow(), budget()).unwrap();
    command(&mut f.guest).unwrap();
    let kv = f.api.kv.lock().unwrap();
    assert_eq!(kv["r"], b"false:denied:nil");
    assert!(String::from_utf8_lossy(&kv["m"]).contains("plugin.toml"));
    drop(kv);
    assert!(f.api.calls().iter().all(|c| c.contains(" store")));
}

#[test]
fn the_sizes_of_the_gate_apply_to_scripts_too() {
    let r = eval("return pcall(patina.store.set, 'k', ('x'):rep(2 * 1024 * 1024))").unwrap();
    assert_eq!(r, "false");
    let r = eval(
        "local ok, e = pcall(patina.store.set, 'k', ('x'):rep(2 * 1024 * 1024)) return e.code",
    )
    .unwrap();
    assert_eq!(r, "too-large");
    assert_eq!(
        ok("local ok, e = pcall(patina.net.fetch, {target = 't', path = 'no-slash'}) return e.code"),
        "invalid"
    );
    assert_eq!(
        ok("local ok, e = pcall(patina.timer.start, 't', 10) return e.code"),
        "invalid"
    );
    assert_eq!(
        ok("local ok, e = pcall(patina.docks.register, {}) return e.code"),
        "unavailable"
    );
    // A value that is no text: an error of the script, not of the host.
    let r = eval("return patina.store.set({}, 'v')").unwrap_err();
    assert!(matches!(r, CallError::Trap(_)), "{r:?}");
}

#[test]
fn the_store_keeps_bytes_and_the_host_answers_come_back() {
    assert_eq!(
        ok("patina.store.set('a', 'x\\0y') return #patina.store.get('a')"),
        "3"
    );
    assert_eq!(ok("return patina.store.get('missing')"), "nil");
    assert_eq!(
        ok("patina.store.set('n', 42) return patina.store.get('n')"),
        "42"
    );
    assert_eq!(ok("local r = patina.net.fetch{target = 'api', path = '/x', method = 'POST', headers = {{'a', 'b'}}, body = 'x'} return r.status .. ':' .. #r.body .. ':' .. #r.headers"), "200:0:0");
    assert_eq!(ok("return patina.panes.read_text(1, 10) == ''"), "true");
    assert_eq!(ok("return patina.panes.cwd(1)"), "nil");
    assert_eq!(ok("return patina.secrets.has('s')"), "true");
}

// ---------------------------------------------------------------------------------------------
// The whole path: the runtime, a sidebar view, a list
// ---------------------------------------------------------------------------------------------

const ALARMS: &str = r#"
local alarms = {
  { id = "a1", text = "Disk almost full", sev = "danger" },
  { id = "a2", text = "Certificate expires", sev = "warning" },
  { id = "a3", text = "Backup done", sev = "success" },
}

function init()
  patina.docks.register {
    views = { { id = "alarms", title = "Alarms", icon = "bell", dock = "right", min_width = 300 } },
    commands = { { id = "ack", title = "Acknowledge", args = { { name = "id" } } } },
  }
  patina.timer.start("refresh", 5000)
end

function view(id, size)
  local items = {}
  for _, a in ipairs(alarms) do
    items[#items + 1] = {
      key = a.id,
      node = ui.row { spacing = 8, ui.badge(a.sev, a.sev), ui.text(a.text, { bold = true }) },
      expand = ui.text { "Raised on " .. a.id, dim = true },
      color = a.sev,
    }
  end
  return ui.column {
    spacing = 4, padding = 8, width = size.width,
    ui.text("Alarms", { bold = true, large = true }),
    ui.list { id = "alarm-list", items = items, empty = "No alarms", toggle_events = true },
  }
end

function on_command(id, args)
  patina.store.set("acked", args.id or "?")
  patina.toast.show("info", "Acknowledged " .. tostring(args.id))
end

function on_ui(view, ev)
  patina.store.set("ui", ev.kind .. ":" .. ev.id .. ":" .. (ev.item and ev.item.key or "-") .. ":" .. tostring(ev.value))
end
"#;

fn rights(names: &[&str]) -> Allowed {
    Allowed::from_rights(
        names
            .iter()
            .map(|n| patina_ids::Right((*n).to_owned()))
            .collect::<Vec<_>>()
            .iter(),
    )
}

fn lua_runtime(
    main: &str,
    allowed: Allowed,
    gate: Arc<dyn crate::RightGate>,
) -> (Runtime, Arc<Recorder>) {
    let rt = Runtime::start().unwrap();
    let api = Arc::new(Recorder::default());
    rt.load_lua(
        &pid("lua"),
        LuaPlugin {
            files: files(main),
            allowed,
            api: api.clone(),
            gate,
            budget: budget(),
        },
        WAIT,
    )
    .unwrap();
    (rt, api)
}

#[test]
fn a_script_registers_a_sidebar_view_and_renders_a_list() {
    let allowed = rights(&["store", "ui.toast", "timer", "dock.sidebar", "dock.command"]);
    let (rt, api) = lua_runtime(ALARMS, allowed, allow());
    let id = pid("lua");

    assert_eq!(rt.call(&id, Call::Init, WAIT), Ok(Reply::Done));
    let c = api.registered.lock().unwrap().remove(0);
    assert_eq!(c.views.len(), 1);
    assert_eq!(c.views[0].id, "alarms");
    assert_eq!(c.views[0].icon.as_deref(), Some("bell"));
    assert_eq!(c.views[0].default_dock, DockSide::Right);
    assert_eq!(c.views[0].min_width, 300);
    assert_eq!(c.commands[0].id, "ack");
    assert_eq!(c.commands[0].args[0].name, "id");
    assert!(api.calls().iter().any(|c| c.starts_with("timer_start")));

    let r = rt
        .call(
            &id,
            Call::View {
                id: "alarms".into(),
                size: SIZE,
            },
            WAIT,
        )
        .unwrap();
    let Reply::Tree(TreeChange::Full(tree)) = r else {
        panic!("{r:?}")
    };
    let root = &tree.nodes[tree.root as usize];
    assert!(matches!(root.kind, Kind::Column(_)));
    assert!(matches!(root.size.width, Length::Fixed(w) if w == 300.0));
    assert_eq!(root.children.len(), 2);
    let Kind::KeyedList(list) = &tree.nodes[root.children[1] as usize].kind else {
        panic!("no list")
    };
    assert_eq!(
        list.items
            .iter()
            .map(|i| i.key.as_str())
            .collect::<Vec<_>>(),
        ["a1", "a2", "a3"]
    );
    assert_eq!(list.items[0].color, Some(Color::Danger));
    assert!(list.items[0].expand.is_some());
    assert_eq!(list.empty.as_deref(), Some("No alarms"));
    assert!(list.toggle_events);
    // The row of the first item: a badge and a bold text.
    let row = &tree.nodes[list.items[0].node as usize];
    assert!(matches!(&row.kind, Kind::Row(r) if r.stack.spacing == 8.0));
    let Kind::Badge(b) = &tree.nodes[row.children[0] as usize].kind else {
        panic!()
    };
    assert_eq!((b.text.as_str(), b.color), ("danger", Color::Danger));
    let Kind::Text(t) = &tree.nodes[row.children[1] as usize].kind else {
        panic!()
    };
    assert_eq!(t.spans[0].text, "Disk almost full");
    assert!(t.spans[0].bold);

    // Commands, UI events and toasts reach the plugin and, through it, the API.
    assert_eq!(
        rt.call(
            &id,
            Call::Command {
                id: "ack".into(),
                args: vec![("id".into(), "a2".into())]
            },
            WAIT
        ),
        Ok(Reply::Done)
    );
    assert_eq!(api.kv.lock().unwrap()["acked"], b"a2");
    let click = UiEvent::Click(UiTarget {
        id: "alarm-list".into(),
        item: Some(ItemRef {
            list_id: "alarm-list".into(),
            key: "a3".into(),
        }),
    });
    assert_eq!(
        rt.call(
            &id,
            Call::Ui {
                view: "alarms".into(),
                event: click
            },
            WAIT
        ),
        Ok(Reply::Done)
    );
    assert_eq!(api.kv.lock().unwrap()["ui"], b"click:alarm-list:a3:nil");
    let change = UiEvent::Change(UiChange {
        target: UiTarget {
            id: "q".into(),
            item: None,
        },
        value: "text".into(),
    });
    rt.call(
        &id,
        Call::Ui {
            view: "alarms".into(),
            event: change,
        },
        WAIT,
    )
    .unwrap();
    assert_eq!(api.kv.lock().unwrap()["ui"], b"change:q:-:text");
    assert!(api.calls().iter().any(|c| c.starts_with("toast")));
}

#[test]
fn the_same_script_without_the_dock_right_does_not_register() {
    let (rt, api) = lua_runtime(ALARMS, rights(&["store", "timer", "ui.toast"]), allow());
    // The allowed set has no dock interface: `patina.docks` is a clear error, the call fails
    // with it and registers nothing.
    let r = rt.call(&pid("lua"), Call::Init, WAIT).unwrap_err();
    assert!(
        matches!(&r, CallError::Plugin(e) if e.code == ErrorCode::Denied),
        "{r:?}"
    );
    assert!(api.registered.lock().unwrap().is_empty());
}

#[test]
fn a_script_without_the_function_answers_unsupported() {
    let (rt, _) = lua_runtime("function on_event() end", Allowed::all(), allow());
    let id = pid("lua");
    for call in [
        Call::View {
            id: "v".into(),
            size: SIZE,
        },
        Call::Pane {
            kind: "k".into(),
            pane: 1,
            size: SIZE,
        },
        Call::Marks("text".into()),
        Call::Command {
            id: "c".into(),
            args: vec![],
        },
    ] {
        assert_eq!(rt.call(&id, call, WAIT), Err(CallError::Unsupported));
    }
    // Calls that need no answer do nothing.
    assert_eq!(rt.call(&id, Call::Init, WAIT), Ok(Reply::Done));
    assert_eq!(
        rt.call(
            &id,
            Call::SettingsChanged {
                key: "k".into(),
                value: Value::Flag(true)
            },
            WAIT
        ),
        Ok(Reply::Done)
    );
}

#[test]
fn what_a_script_answers_is_checked_like_what_a_component_answers() {
    let main = r#"
      function view(id)
        if id == "dup" then
          return ui.column { ui.text("a", { }), ui.button { id = "same", label = "x" }, ui.button { id = "same", label = "y" } }
        elseif id == "deep" then
          local n = ui.text("x")
          for _ = 1, 40 do n = ui.column { n } end
          return n
        elseif id == "icon" then
          return ui.icon("not-an-icon-name")
        elseif id == "kind" then
          return { kind = "nope" }
        elseif id == "plain" then
          return { 1, 2, 3 }
        elseif id == "cycle" then
          local t = ui.column {}
          t[1] = t
          return t
        elseif id == "unchanged" then
          return ui.unchanged()
        elseif id == "nothing" then
          return nil
        elseif id == "bad color" then
          return ui.badge("x", "pink")
        end
      end"#;
    let (rt, _) = lua_runtime(main, Allowed::all(), allow());
    let id = pid("lua");
    let call = |v: &str| {
        rt.call(
            &id,
            Call::View {
                id: v.into(),
                size: SIZE,
            },
            WAIT,
        )
    };
    for bad in ["dup", "deep", "icon", "kind", "plain", "cycle", "bad color"] {
        let r = call(bad).unwrap_err();
        assert!(matches!(r, CallError::Invalid(_)), "{bad}: {r:?}");
    }
    assert_eq!(call("unchanged"), Ok(Reply::Tree(TreeChange::Unchanged)));
    assert_eq!(call("nothing"), Ok(Reply::Tree(TreeChange::Unchanged)));
}

#[test]
fn a_script_answers_updates_marks_and_cards() {
    let main = r#"
      function view(id)
        return ui.update {
          ui.list_update { id = "l", remove = { "old" }, order = { "b", "a" },
                           upsert = { { key = "a", node = ui.text("A") }, { key = "b", node = ui.row { ui.badge("B") } } } },
          ui.replace(ui.text { "new", id = "t" }),
        }
      end
      function marks(text)
        local out = {}
        local from = 1
        while true do
          local s, e = text:find("ERROR %d+", from)
          if not s then break end
          out[#out + 1] = { from = s, to = e, color = "danger", underline = "wavy", hover = "err", data = text:sub(s, e) }
          from = e + 1
        end
        return out
      end
      function hover(id, ctx)
        return { title = "Error " .. ctx.data, body = { "line one", { "bold ", ui.span("part", { bold = true, color = "accent" }) } },
                 buttons = { { label = "Copy", command = "app.copy" } } }
      end
    "#;
    let (rt, _) = lua_runtime(main, Allowed::all(), allow());
    let id = pid("lua");

    let r = rt
        .call(
            &id,
            Call::View {
                id: "x".into(),
                size: SIZE,
            },
            WAIT,
        )
        .unwrap();
    let Reply::Tree(TreeChange::Update(patches)) = r else {
        panic!("{r:?}")
    };
    assert_eq!(patches.len(), 2);
    let Patch::ListUpdate(l) = &patches[0] else {
        panic!()
    };
    assert_eq!(
        (l.id.as_str(), l.remove.clone(), l.order.clone()),
        (
            "l",
            vec!["old".to_owned()],
            Some(vec!["b".to_owned(), "a".to_owned()])
        )
    );
    assert_eq!(l.upsert.len(), 2);
    assert_eq!(l.pool.len(), 3);
    let Patch::Replace(t) = &patches[1] else {
        panic!()
    };
    assert_eq!(t.nodes[t.root as usize].id.as_deref(), Some("t"));

    let text = "ok ERROR 42 and ERROR 7!";
    let r = rt.call(&id, Call::Marks(text.into()), WAIT).unwrap();
    let Reply::Marks(m) = r else { panic!() };
    assert_eq!(m.len(), 2);
    // `from` and `to` are the positions of string.find (1-based, to included); the host gets
    // byte offsets (0-based, end excluded).
    assert_eq!(&text[m[0].start as usize..m[0].end as usize], "ERROR 42");
    assert_eq!(&text[m[1].start as usize..m[1].end as usize], "ERROR 7");
    assert_eq!(m[0].style.underline, Underline::Wavy);
    assert_eq!(m[0].hover.as_deref(), Some("err"));

    let ctx = HoverCtx {
        pane: Some(3),
        text: "ERROR 42".into(),
        data: Some("ERROR 42".into()),
    };
    let r = rt
        .call(
            &id,
            Call::Hover {
                id: "err".into(),
                ctx,
            },
            WAIT,
        )
        .unwrap();
    let Reply::Card(c) = r else { panic!() };
    assert_eq!(c.title, "Error ERROR 42");
    assert_eq!(c.body.len(), 2);
    assert_eq!(c.body[1].len(), 2);
    assert!(c.body[1][1].bold);
    assert_eq!(c.body[1][1].color, Color::Accent);
    assert_eq!(c.buttons[0].command, "app.copy");
    // Marks that do not fit the text are refused by the checker, as for any guest.
    let (rt2, _) = lua_runtime(
        "function marks() return {{ from = 1, to = 1000 }} end",
        Allowed::all(),
        allow(),
    );
    let r = rt2
        .call(&pid("lua"), Call::Marks("short".into()), WAIT)
        .unwrap_err();
    assert!(matches!(r, CallError::Invalid(_)), "{r:?}");
}

#[test]
fn events_commands_and_settings_reach_the_script() {
    let main = r#"
      function on_event(e) patina.store.set("event", e.kind .. "|" .. tostring(e.pane) .. "|" .. e.data) end
      function settings_changed(k, v) patina.store.set("setting", k .. "=" .. tostring(v) .. ":" .. tostring(math.type(v)) .. type(v)) end
    "#;
    let (rt, api) = lua_runtime(main, Allowed::all(), allow());
    let id = pid("lua");
    let ev = Event {
        kind: "pane.opened".into(),
        pane: Some(7),
        data: r#"{"a":1}"#.into(),
    };
    rt.call(&id, Call::Event(ev), WAIT).unwrap();
    assert_eq!(api.kv.lock().unwrap()["event"], br#"pane.opened|7|{"a":1}"#);
    for (v, want) in [
        (Value::Flag(true), "k=true:nilboolean"),
        (Value::Integer(5), "k=5:integernumber"),
        (Value::Number(1.5), "k=1.5:floatnumber"),
        (Value::Text("t".into()), "k=t:nilstring"),
    ] {
        rt.call(
            &id,
            Call::SettingsChanged {
                key: "k".into(),
                value: v,
            },
            WAIT,
        )
        .unwrap();
        assert_eq!(api.kv.lock().unwrap()["setting"], want.as_bytes());
    }
}

#[test]
fn contributions_of_every_kind_are_read() {
    let main = r#"
      function init()
        patina.docks.register {
          views = { { id = "v", title = "V" } },
          pane_types = { { kind = "p", title = "P", embeds_terminal = true, opens_with = "x" } },
          bar_items = {
            { id = "b1", bar = "status-bar", title = "B1", content = { text = "hi" } },
            { id = "b2", bar = "pane_header", title = "B2", applies = "pane.is_ssh", order = 3, default_on = false,
              content = { badge = { text = "x", color = "warning" } } },
            { id = "b3", bar = "top-bar", title = "B3", content = { button = { label = "Go", command = "plugin.c" } } },
            { id = "b4", bar = "pane-footer", title = "B4", content = { counter = { label = "n", value = 3 } } },
            { id = "b5", bar = "status-bar", title = "B5", content = { view = "v" } },
          },
          marks = { { id = "m", pattern = "%d+", style = { color = "info", underline = "dotted", background = true }, hover = "h" } },
          hovers = { { id = "h", title = "T", body = { "a", "b" }, buttons = { { label = "L", command = "c" } } } },
          menu = { { id = "mi", title = "M", command = "plugin.c", group = "selection" } },
          commands = { { id = "c", title = "C", category = "X", right = "commands.run",
                         args = { { name = "a", kind = "choice", choices = { "1", "2" } } } } },
          bindings = { { chord = "ctrl+k", command = "plugin.c", args = { b = "2", a = "1" } } },
          settings = { { id = "s", title = "S", settings = {
            { key = "k1", title = "K1", kind = "flag", default = true },
            { key = "k2", title = "K2", kind = { integer = { min = 1, max = 9, step = 2 } }, default = 3 },
            { key = "k3", title = "K3", kind = { choice = { "a", { value = "b", label = "Bee" } } }, default = "a", restart = true },
            { key = "k4", title = "K4", kind = { text = { secret = true } }, default = "", help = "h" },
          } } },
        }
      end"#;
    let (rt, api) = lua_runtime(main, Allowed::all(), allow());
    rt.call(&pid("lua"), Call::Init, WAIT).unwrap();
    let c = api.registered.lock().unwrap().remove(0);
    assert_eq!(c.pane_types[0].opens_with.as_deref(), Some("x"));
    assert_eq!(c.bar_items.len(), 5);
    assert_eq!(c.bar_items[1].bar, Bar::PaneHeader);
    assert!(!c.bar_items[1].default_on);
    assert_eq!(c.bar_items[1].order, 3);
    assert!(matches!(&c.bar_items[2].content, ItemContent::Button(b) if b.command == "plugin.c"));
    assert!(matches!(&c.bar_items[3].content, ItemContent::Counter(n) if n.value == 3));
    assert!(matches!(&c.bar_items[4].content, ItemContent::View(v) if v == "v"));
    assert_eq!(c.marks[0].style.underline, Underline::Dotted);
    assert!(c.marks[0].style.background);
    assert_eq!(c.hovers[0].body, ["a", "b"]);
    assert_eq!(c.menu[0].group, MenuGroup::Selection);
    assert_eq!(c.commands[0].args[0].choices, ["1", "2"]);
    assert_eq!(c.commands[0].right.as_deref(), Some("commands.run"));
    assert_eq!(
        c.bindings[0].args,
        [
            ("a".to_owned(), "1".to_owned()),
            ("b".to_owned(), "2".to_owned())
        ]
    );
    let s = &c.settings[0].settings;
    assert!(matches!(s[1].kind, SettingKind::Integer((1, 9, 2))));
    assert!(
        matches!(&s[2].kind, SettingKind::Choice(o) if o[1].label == "Bee" && o[0].label == "a")
    );
    assert!(s[2].restart);
    assert!(matches!(&s[3].kind, SettingKind::Text(t) if t.secret));
    assert_eq!(s[3].help.as_deref(), Some("h"));

    // A wrong field names its place.
    let (rt, _) = lua_runtime(
        "function init() patina.docks.register { views = { { id = 'v', title = 7, dock = 'middle' } } } end",
        Allowed::all(),
        allow(),
    );
    let r = rt.call(&pid("lua"), Call::Init, WAIT).unwrap_err();
    assert!(
        matches!(&r, CallError::Plugin(e) if e.code == ErrorCode::Invalid && e.message.contains("views[1]")),
        "{r:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// More attacks, and the helpers
// ---------------------------------------------------------------------------------------------

#[test]
fn a_script_learns_no_addresses() {
    assert_eq!(ok("return tostring({})"), "table");
    assert_eq!(
        ok("return tostring(print) .. tostring(function() end)"),
        "nilfunction"
    );
    assert_eq!(
        ok("return string.format('%s|%s', {}, function() end)"),
        "table|function"
    );
    assert_eq!(
        ok("return tostring(setmetatable({}, {__tostring = function() return 'mine' end}))"),
        "mine"
    );
    assert_eq!(
        ok("return string.format('%5.2f|%d|%s', 1.5, 3, 'x')"),
        " 1.50|3|x"
    );
    assert_eq!(ok("return string.format('100%%')"), "100%");
    for f in ["%p", "%-5p", "%5.1p", "x %% %p"] {
        let r = eval(&format!("return string.format({f:?}, {{}})")).unwrap_err();
        assert!(
            matches!(&r, CallError::Trap(m) if m.contains("%p")),
            "{f}: {r:?}"
        );
    }
    assert!(eval("return ('%p'):format('x')").is_err());
}

#[test]
fn closing_a_variable_cannot_outlive_the_limits() {
    // The handler of a to-be-closed variable runs while a dead call unwinds.
    let b = Budget {
        fuel: 3_000_000,
        ticks: 600,
        memory: 32 << 20,
    };
    let r = eval_with(
        "local x <close> = setmetatable({}, {__close = function() while true do end end}) while true do end",
        b,
    )
    .unwrap_err();
    assert_eq!(r, CallError::OutOfFuel);
}

#[test]
fn closing_values_of_every_kind_cannot_outlive_the_limits() {
    let b = Budget {
        fuel: 3_000_000,
        ticks: 600,
        memory: 32 << 20,
    };
    // The closing value of a generic `for`, a metatable changed after the declaration, and a
    // handler that fails and loops inside `pcall`.
    for src in [
        "local mt = {__close = function() end} local c = setmetatable({}, mt) mt.__close = function() while true do end end for _ in function() return nil end, nil, nil, c do while true do end end",
        "local mt = {__close = function() end} local x <close> = setmetatable({}, mt) mt.__close = function() pcall(function() while true do end end) while true do end end while true do end",
        "local x <close> = setmetatable({}, {__close = function() error('x') end}) while true do end",
    ] {
        assert_eq!(eval_with(src, b).unwrap_err(), CallError::OutOfFuel, "{src}");
    }
}

#[test]
fn the_string_library_cannot_be_turned_against_the_host() {
    // The metatable of strings leads to the table `string`; changing it changes this call only.
    assert!(eval("string.find = nil return ('x'):find('x')").is_err());
    // Whatever the script does to `string`, `math`, `table`, `_G`, the next call is untouched.
    assert_eq!(ok("return ('x'):find('x')"), "1");
    // rawset on the globals, setmetatable on the globals, on `string`:
    assert_eq!(ok("rawset(_G, 'x', 1) setmetatable(_G, {__index = function() return 5 end}) return undefinedname"), "5");
    assert_eq!(
        ok("setmetatable(string, {__index = function() error('boom') end}) return #('abc')"),
        "3"
    );
}

#[test]
fn json_goes_both_ways() {
    assert_eq!(ok("local t = patina.json.decode('{\"a\": [1, 2.5, \"x\", true, null], \"b\": {\"c\": 7}}') return t.a[1] .. ':' .. t.a[2] .. ':' .. t.a[3] .. ':' .. tostring(t.a[4]) .. ':' .. tostring(t.a[5] == patina.json.null) .. ':' .. t.b.c .. ':' .. math.type(t.a[1])"), "1:2.5:x:true:true:7:integer");
    assert_eq!(
        ok("return patina.json.encode({b = {1, 2, {x = 'y'}}, a = true, c = patina.json.null})"),
        r#"{"a":true,"b":[1,2,{"x":"y"}],"c":null}"#
    );
    assert_eq!(
        ok("return patina.json.encode('quote\" \\\\n')"),
        r#""quote\" \\n""#
    );
    assert_eq!(
        ok("local v, e = patina.json.decode('{oops') return tostring(v) .. ':' .. e:sub(1, 5)"),
        "nil:json:"
    );
    assert_eq!(
        ok("return patina.json.decode(('['):rep(1000) .. (']'):rep(1000)) == nil"),
        "true"
    );
    // What cannot be written is an error of the script.
    for v in [
        "function() end",
        "0/0",
        "{[{}] = 1}",
        "string.char(255)",
        "(function() local t = {} t[1] = t return t end)()",
    ] {
        let r = eval(&format!("return patina.json.encode({v})")).unwrap_err();
        assert!(matches!(r, CallError::Trap(_)), "{v}: {r:?}");
    }
    let r =
        eval("return #patina.json.encode(patina.json.decode('[' .. ('0,'):rep(1.5e5) .. '0]'))")
            .unwrap();
    assert!(r.parse::<usize>().unwrap() >= 300_000, "{r}");
    // More entries than the list cap is an error, not a slow call.
    assert!(matches!(
        eval("return patina.json.encode(patina.json.decode('[' .. ('0,'):rep(5e5) .. '0]'))")
            .unwrap_err(),
        CallError::Trap(_)
    ));
    // Over the cap of 2 MiB the text is refused, not parsed.
    assert_eq!(
        ok("return patina.json.decode('[' .. ('0,'):rep(2e6) .. '0]') == nil"),
        "true"
    );
    assert_eq!(
        ok("return patina.json.decode(('['):rep(3e6)) == nil"),
        "true"
    );
}

#[test]
fn an_error_value_cannot_run_code_or_loop_when_the_host_reads_it() {
    // The host turns the error of a script into text; neither the text conversion of the value
    // nor an `__index` or `__len` on it may run unbounded.
    for src in [
        "error(setmetatable({}, {__tostring = function() while true do end end}))",
        "error(setmetatable({}, {__tostring = function() return string.rep('x', 1e9) end}))",
        "error(setmetatable({}, {__index = function() while true do end end}))",
        "error(setmetatable({}, {__len = function() while true do end end}))",
        "error(setmetatable({}, {__name = string.rep('x', 1e8)}))",
        "error(string.rep('x', 1e8))",
    ] {
        let r = eval(src);
        assert!(
            matches!(
                r,
                Err(CallError::Trap(_)
                    | CallError::Timeout
                    | CallError::OutOfMemory
                    | CallError::OutOfFuel
                    | CallError::TimeLimit)
            ),
            "{src}: {r:?}"
        );
    }
}

#[test]
fn a_value_with_metamethods_cannot_run_code_inside_the_host_functions() {
    // json.encode, string.format and table.concat see a table with metamethods: they must stay
    // inside the budgets, never loop for good.
    for src in [
        "return patina.json.encode(setmetatable({}, {__index = function() while true do end end}))",
        "return patina.json.encode(setmetatable({}, {__pairs = function() while true do end end}))",
        "return string.format('%s', setmetatable({}, {__tostring = function() while true do end end}))",
        "return table.concat(setmetatable({}, {__index = function() while true do end end, __len = function() return 1e9 end}))",
    ] {
        let r = eval(src);
        assert!(
            matches!(
                r,
                Err(
                    CallError::Trap(_)
                        | CallError::Timeout
                        | CallError::OutOfMemory
                        | CallError::OutOfFuel
                        | CallError::TimeLimit
                )
            ) || r.is_ok(),
            "{src}: {r:?}"
        );
    }
}

#[test]
fn a_script_builds_struck_text_and_a_checkbox() {
    let main = r#"
      function view(id, size)
        return ui.column {
          ui.text { "plain ", ui.span("gone", { strike = true }), id = "t" },
          ui.text("all struck", { strike = true }),
          ui.checkbox { id = "done", label = "Done", checked = true },
          ui.checkbox { id = "todo", label = "Todo" },
        }
      end"#;
    let (rt, _) = lua_runtime(main, Allowed::all(), allow());
    let r = rt
        .call(
            &pid("lua"),
            Call::View {
                id: "v".into(),
                size: SIZE,
            },
            WAIT,
        )
        .unwrap();
    let Reply::Tree(TreeChange::Full(tree)) = r else {
        panic!("{r:?}")
    };
    let spans: Vec<(String, bool)> = tree
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Text(t) => Some(t.spans.iter().map(|s| (s.text.clone(), s.strike))),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(
        spans,
        vec![
            ("plain ".to_owned(), false),
            ("gone".to_owned(), true),
            ("all struck".to_owned(), true)
        ]
    );
    let boxes: Vec<(Option<String>, String, bool)> = tree
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Checkbox(c) => Some((n.id.clone(), c.label.clone(), c.checked)),
            _ => None,
        })
        .collect();
    assert_eq!(
        boxes,
        vec![
            (Some("done".to_owned()), "Done".to_owned(), true),
            (Some("todo".to_owned()), "Todo".to_owned(), false)
        ]
    );
}

#[test]
fn a_script_gives_card_buttons_arguments_and_a_bar_item_several_counters() {
    let main = r#"
      function init()
        patina.docks.register{
          bar_items = {{ id = "t", bar = "status-bar", title = "t", content = { counters = {
            { label = "a", value = 3, color = "danger" }, { label = "b", value = 0 } } } }},
        }
      end
      function hover(id, ctx)
        return { title = "t", body = {}, buttons = {
          { label = "Go", command = "c", args = { host = "web01", n = "2" } } } }
      end"#;
    let (rt, api) = lua_runtime(main, Allowed::all(), allow());
    let id = pid("lua");
    rt.call(&id, Call::Init, WAIT).unwrap();
    let registered = api.registered.lock().unwrap();
    let ItemContent::Counters(list) = &registered[0].bar_items[0].content else {
        panic!("{:?}", registered[0].bar_items[0].content)
    };
    assert_eq!(list.len(), 2);
    assert_eq!((list[0].value, list[0].color), (3, Color::Danger));
    assert_eq!((list[1].value, list[1].color), (0, Color::Default));
    drop(registered);
    let r = rt
        .call(
            &id,
            Call::Hover {
                id: "h".into(),
                ctx: HoverCtx {
                    pane: Some(1),
                    text: "x".into(),
                    data: None,
                },
            },
            WAIT,
        )
        .unwrap();
    let Reply::Card(card) = r else {
        panic!("{r:?}")
    };
    let mut args = card.buttons[0].args.clone();
    args.sort();
    assert_eq!(
        args,
        vec![
            ("host".to_owned(), "web01".to_owned()),
            ("n".to_owned(), "2".to_owned())
        ]
    );
}

#[test]
fn a_command_that_a_plugin_ran_is_no_action_of_the_user() {
    // `dock.open` is the right to open a view with no user action behind it: a plugin that runs
    // its own command with `commands.run` must not get around it.
    struct Sidebar;
    impl crate::RightGate for Sidebar {
        fn check(
            &self,
            _: &patina_ids::PluginId,
            right: &patina_ids::Right,
            _: Option<&str>,
        ) -> Gate {
            if matches!(right.0.as_str(), "store" | "dock.sidebar") {
                Gate::Allow
            } else {
                Gate::Deny("not granted".into())
            }
        }
    }
    let main = "function on_command()
        patina.store.set('r', tostring((pcall(patina.docks.open_view, 'main'))))
    end";
    let mut f = guest_with(files(main), Allowed::all(), Arc::new(Sidebar), budget()).unwrap();
    let go = |call: Call, f: &mut Fixture| {
        dispatch(&mut f.guest, &call).unwrap();
        let kv = f.api.kv.lock().unwrap();
        String::from_utf8(kv["r"].clone()).unwrap()
    };
    let (id, args) = ("t".to_owned(), Vec::new());
    assert_eq!(
        go(
            Call::Command {
                id: id.clone(),
                args: args.clone()
            },
            &mut f
        ),
        "true",
        "the user's command opens the view"
    );
    assert_eq!(
        go(Call::PluginCommand { id, args }, &mut f),
        "false",
        "a command run by a plugin needs dock.open"
    );
}

#[test]
fn the_calls_of_api_71_refuse_what_does_not_fit_and_never_panic() {
    // Wrong types, NUL bytes, invalid UTF-8, huge sizes, odd extensions.
    let r = ok("local out = {}
        local function try(name, f, ...)
          local ok, e = pcall(f, ...)
          out[#out + 1] = name .. '=' .. tostring(ok) .. ':' .. (type(e) == 'table' and tostring(e.code) or 'x')
        end
        local f = patina.files
        try('ext-number', f.open, 'a', 't', {1, {}})
        try('ext-nul', f.open, 'a', 't', {'a\\0'})
        try('ext-long', f.open, 'a', 't', {('x'):rep(17)})
        try('ext-many', f.open, 'a', 't', {'a','b','c','d','e','f','g','h','i'})
        try('id-empty', f.open, '', 't', {})
        try('id-nul', f.open, 'a\\0b', 't', {})
        try('id-long', f.open, ('x'):rep(65), 't', {})
        try('id-utf8', f.open, '\\xff', 't', {})
        try('name-slash', f.save, 'a', 't', 'x/y', 'd')
        try('name-nul', f.save, 'a', 't', 'x\\0y', 'd')
        try('name-dots', f.save, 'a', 't', '..', 'd')
        try('name-long', f.save, 'a', 't', ('x'):rep(256), 'd')
        try('data-big', f.save, 'a', 't', 'x', ('x'):rep(4 * 1024 * 1024 + 1))
        try('data-table', f.save, 'a', 't', 'x', {})
        try('take-nul', f.take, 'a\\0')
        try('host-str', patina.panes.host, 'x')
        try('host-neg', patina.panes.host, -1)
        return table.concat(out, ';')");
    for part in r.split(';') {
        let (name, rest) = part.split_once('=').unwrap();
        // Every one of them is an error that says why (a code), none of them reached the API.
        assert!(rest.starts_with("false:"), "{name}: {rest}");
        // A value of the wrong Lua type is the interpreter's own error, the rest a code.
        assert!(
            name.starts_with("host-") || !rest.ends_with(":x"),
            "{name}: {rest}"
        );
    }
}
