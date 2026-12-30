// SPDX-License-Identifier: GPL-3.0-or-later
use std::sync::Arc;
use std::time::Duration;

use super::support::*;
use crate::guest::Guest;
use crate::wit::patina::plugin::types::{ErrorCode, ViewSize};
use crate::{
    Allowed, Budget, Call, CallError, Gate, Gated, Iface, LoadError, Reply, Runtime, WasmGuest,
    WasmPlugin,
};

const WAIT: Duration = Duration::from_secs(60);
const SIZE: ViewSize = ViewSize {
    width: 300,
    height: 400,
};

fn load(
    rt: &Runtime,
    name: &str,
    bytes: Vec<u8>,
    allowed: Allowed,
    gate: Arc<dyn crate::RightGate>,
    budget: Budget,
) -> (Arc<Recorder>, Result<(), LoadError>) {
    let api = Arc::new(Recorder::default());
    let plugin = WasmPlugin {
        bytes,
        allowed,
        api: api.clone(),
        gate,
        budget,
    };
    let r = rt.load_wasm(&pid(name), plugin, WAIT);
    (api, r)
}

fn small() -> Budget {
    Budget {
        fuel: 50_000_000,
        ticks: 3,
        memory: 32 << 20,
    }
}

#[test]
fn a_benign_component_answers_every_call() {
    let rt = Runtime::start().unwrap();
    let bytes = component("", &[("view", VIEW_UNCHANGED)]);
    let (_, r) = load(
        &rt,
        "ok",
        bytes,
        Allowed::default(),
        allow(),
        Budget::default(),
    );
    r.unwrap();
    let id = pid("ok");
    assert_eq!(rt.call(&id, Call::Init, WAIT), Ok(Reply::Done));
    let view = Call::View {
        id: "main".into(),
        size: SIZE,
    };
    assert!(matches!(rt.call(&id, view, WAIT), Ok(Reply::Tree(_))));
    assert_eq!(
        rt.call(&id, Call::Marks("abc".into()), WAIT),
        Ok(Reply::Marks(vec![]))
    );
}

#[test]
fn a_trap_ends_the_call_not_the_runtime() {
    let rt = Runtime::start().unwrap();
    let bytes = component("", &[("init", "unreachable")]);
    load(&rt, "trap", bytes, Allowed::default(), allow(), small())
        .1
        .unwrap();
    let (_, r) = load(
        &rt,
        "good",
        component("", &[]),
        Allowed::default(),
        allow(),
        small(),
    );
    r.unwrap();
    assert!(matches!(
        rt.call(&pid("trap"), Call::Init, WAIT),
        Err(CallError::Trap(_))
    ));
    // The same plugin and the others go on.
    assert!(matches!(
        rt.call(&pid("trap"), Call::Init, WAIT),
        Err(CallError::Trap(_))
    ));
    assert_eq!(rt.call(&pid("good"), Call::Init, WAIT), Ok(Reply::Done));
}

#[test]
fn out_of_fuel_ends_the_call() {
    let rt = Runtime::start().unwrap();
    let spin = "(loop $l (br $l)) (i32.const 0)";
    // Plenty of time, little fuel: the fuel ends it.
    let budget = Budget {
        fuel: 1_000_000,
        ticks: 600,
        memory: 32 << 20,
    };
    load(
        &rt,
        "spin",
        component("", &[("init", spin)]),
        Allowed::default(),
        allow(),
        budget,
    )
    .1
    .unwrap();
    assert_eq!(
        rt.call(&pid("spin"), Call::Init, WAIT),
        Err(CallError::OutOfFuel)
    );
}

#[test]
fn a_call_that_never_returns_is_ended_by_the_wall_clock() {
    let rt = Runtime::spawn(8, 3).unwrap();
    let spin = "(loop $l (br $l)) (i32.const 0)";
    // Fuel for hours, two ticks of time.
    let budget = Budget {
        fuel: u64::MAX / 2,
        ticks: 2,
        memory: 32 << 20,
    };
    load(
        &rt,
        "spin",
        component("", &[("init", spin)]),
        Allowed::default(),
        allow(),
        budget,
    )
    .1
    .unwrap();
    load(
        &rt,
        "good",
        component("", &[]),
        Allowed::default(),
        allow(),
        budget,
    )
    .1
    .unwrap();
    let started = std::time::Instant::now();
    assert_eq!(
        rt.call(&pid("spin"), Call::Init, WAIT),
        Err(CallError::TimeLimit)
    );
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(rt.call(&pid("good"), Call::Init, WAIT), Ok(Reply::Done));
}

#[test]
fn memory_growth_is_limited() {
    let rt = Runtime::start().unwrap();
    // 64 MiB at a time, over and over, against a limit of 32 MiB.
    let grow = "(loop $l (drop (memory.grow (i32.const 1024))) (br $l)) (i32.const 0)";
    load(
        &rt,
        "grow",
        component("", &[("init", grow)]),
        Allowed::default(),
        allow(),
        small(),
    )
    .1
    .unwrap();
    assert_eq!(
        rt.call(&pid("grow"), Call::Init, WAIT),
        Err(CallError::OutOfMemory)
    );
}

#[test]
fn a_timed_call_tells_how_long_the_plugin_ran_and_not_how_long_it_waited() {
    let rt = Runtime::start().unwrap();
    let spin = "(loop $l (br $l)) (i32.const 0)";
    load(
        &rt,
        "spin",
        component("", &[("init", spin)]),
        Allowed::default(),
        allow(),
        small(),
    )
    .1
    .unwrap();
    let (r, took) = rt.call_timed(&pid("spin"), Call::Init, WAIT);
    assert_eq!(r, Err(CallError::OutOfFuel));
    assert!(
        took > Duration::ZERO && took < Duration::from_secs(30),
        "{took:?}"
    );
    let (r, took) = rt.call_timed(&pid("nobody"), Call::Init, WAIT);
    assert_eq!(r, Err(CallError::NoPlugin));
    assert!(took < Duration::from_secs(1));
}

#[test]
fn several_memories_share_one_memory_budget() {
    let rt = Runtime::start().unwrap();
    // Two memories of 25 MiB each and the 1 MiB of the component's own, against 32 MiB: each
    // one alone is under the limit, together they are not.
    let (_, r) = load(
        &rt,
        "many",
        component("(memory 400)\n(memory 400)\n", &[]),
        Allowed::default(),
        allow(),
        small(),
    );
    assert!(
        r.is_ok(),
        "the component loads (the limit is per call): {r:?}"
    );
    assert_eq!(
        rt.call(&pid("many"), Call::Init, WAIT),
        Err(CallError::OutOfMemory)
    );
}

#[test]
fn a_component_over_the_size_limit_is_refused() {
    let rt = Runtime::start().unwrap();
    let big = vec![0u8; crate::limits::MAX_COMPONENT + 1];
    let (_, r) = load(&rt, "big", big, Allowed::all(), allow(), small());
    assert_eq!(r, Err(LoadError::TooLarge));
    let (_, r) = load(
        &rt,
        "junk",
        b"not a component".to_vec(),
        Allowed::all(),
        allow(),
        small(),
    );
    assert!(matches!(r, Err(LoadError::Invalid(_))));
}

/// The log import of the core module: (level, ptr, len).
const LOG_IMPORT: &str =
    r#"(import "patina:plugin/log@7.0.0" "log" (func $log (param i32 i32 i32)))"#;
/// `store.set(key, value)` returns `result<_, error>` at the pointer; `init` returns it as is.
const STORE_IMPORT: &str =
    r#"(import "patina:plugin/store@7.0.0" "set" (func $set (param i32 i32 i32 i32 i32)))"#;
const STORE_CALL: &str = "(call $set (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 1024)) (i32.const 1024)";

#[test]
fn a_component_importing_an_interface_without_the_right_fails_to_load() {
    let rt = Runtime::start().unwrap();
    let bytes = component(
        LOG_IMPORT,
        &[(
            "init",
            "(call $log (i32.const 1) (i32.const 0) (i32.const 0)) (i32.const 1024)",
        )],
    );
    let (_, r) = load(
        &rt,
        "log",
        bytes.clone(),
        Allowed::default(),
        allow(),
        small(),
    );
    let err = r.unwrap_err();
    assert_eq!(
        err,
        LoadError::Import {
            import: "patina:plugin/log@7.0.0".into(),
            right: Some("log")
        }
    );
    assert!(err.to_string().contains("needs the right “log”"), "{err}");
    // With the right it loads, and an unrelated interface does not open it.
    let (_, r) = load(
        &rt,
        "log",
        bytes.clone(),
        Allowed::from_rights([&patina_ids::Right("net.fetch".into())]),
        allow(),
        small(),
    );
    assert!(r.is_err());
    let (_, r) = load(
        &rt,
        "log",
        bytes,
        Allowed::from_rights([&patina_ids::Right("log".into())]),
        allow(),
        small(),
    );
    r.unwrap();
}

#[test]
fn a_component_importing_anything_outside_the_world_fails_to_load() {
    let rt = Runtime::start().unwrap();
    let bytes =
        wat::parse_str(r#"(component (import "wasi:cli/environment@0.2.0" (instance)))"#).unwrap();
    let (_, r) = load(&rt, "wasi", bytes, Allowed::all(), allow(), small());
    assert_eq!(
        r,
        Err(LoadError::Import {
            import: "wasi:cli/environment@0.2.0".into(),
            right: None
        })
    );
}

#[test]
fn an_import_with_a_denying_gate_returns_the_denied_error_and_never_reaches_the_api() {
    let rt = Runtime::start().unwrap();
    let bytes = component(STORE_IMPORT, &[("init", STORE_CALL)]);
    let (api, r) = load(&rt, "store", bytes.clone(), Allowed::all(), deny(), small());
    r.unwrap();
    match rt.call(&pid("store"), Call::Init, WAIT) {
        Err(CallError::Plugin(e)) => assert_eq!(e.code, ErrorCode::Denied, "{e:?}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(api.calls(), Vec::<String>::new());
    // Ask: the plugin is told to wait for the user.
    let (api, r) = load(
        &rt,
        "store",
        bytes.clone(),
        Allowed::all(),
        Arc::new(Fixed(Gate::Ask)),
        small(),
    );
    r.unwrap();
    match rt.call(&pid("store"), Call::Init, WAIT) {
        Err(CallError::Plugin(e)) => assert_eq!(e.code, ErrorCode::NeedsApproval),
        other => panic!("{other:?}"),
    }
    assert!(api.calls().is_empty());
    // Allow: the API is called, with the permit of the right.
    let (api, r) = load(&rt, "store", bytes, Allowed::all(), allow(), small());
    r.unwrap();
    assert_eq!(rt.call(&pid("store"), Call::Init, WAIT), Ok(Reply::Done));
    assert_eq!(api.calls(), vec!["store_set store"]);
}

/// Every import of the world, called through `Gated` (the one place the WASM and Lua glue use):
/// with a denying gate each one returns `denied` and the API sees nothing.
#[test]
fn with_a_denying_gate_every_import_is_denied() {
    use crate::wit::patina::plugin::net;
    use crate::wit::patina::plugin::types::{Contributions, Level, Value};
    let api = Arc::new(Recorder::default());
    let g = Gated::new(pid("p"), api.clone(), deny());
    g.set_registering(true);
    let denied = |r: Result<(), crate::wit::patina::plugin::types::Error>| {
        assert_eq!(r.unwrap_err().code, ErrorCode::Denied);
    };
    let empty = Contributions {
        views: vec![],
        pane_types: vec![],
        bar_items: vec![],
        marks: vec![],
        hovers: vec![],
        menu: vec![],
        commands: vec![],
        bindings: vec![],
        settings: vec![],
    };
    let request = net::Request {
        target: "t".into(),
        method: net::Method::Get,
        path: "/".into(),
        headers: vec![],
        secret_headers: vec![],
        body: None,
    };
    g.log(Level::Info, "x");
    assert_eq!(g.fetch(request).unwrap_err().code, ErrorCode::Denied);
    assert_eq!(g.store_get("k").unwrap_err().code, ErrorCode::Denied);
    denied(g.store_set("k", b"v"));
    assert_eq!(g.store_delete("k").unwrap_err().code, ErrorCode::Denied);
    assert_eq!(g.store_keys("").unwrap_err().code, ErrorCode::Denied);
    denied(g.store_clear());
    assert_eq!(g.secret_has("s").unwrap_err().code, ErrorCode::Denied);
    assert_eq!(g.secret_names().unwrap_err().code, ErrorCode::Denied);
    assert_eq!(g.pane_read_text(1, 10).unwrap_err().code, ErrorCode::Denied);
    assert_eq!(g.pane_selection(1).unwrap_err().code, ErrorCode::Denied);
    assert_eq!(g.pane_cwd(1).unwrap_err().code, ErrorCode::Denied);
    denied(g.pane_send_text(1, "ls"));
    denied(g.run_command("pane.split.right", &[]));
    denied(g.events_subscribe(&["pane.opened".into()]));
    denied(g.events_publish("x", "{}"));
    denied(g.toast(Level::Info, "hi"));
    denied(g.clipboard_write("x"));
    assert_eq!(g.setting_get("k").unwrap_err().code, ErrorCode::Denied);
    denied(g.setting_set("k", Value::Flag(true)));
    denied(g.refresh("v"));
    denied(g.timer_start("t", 1000, true));
    denied(g.timer_cancel("t"));
    // Registering needs a right for each kind it uses; an empty one needs none.
    let mut c = empty;
    c.commands.push(crate::wit::patina::plugin::types::Command {
        id: "go".into(),
        title: "go".into(),
        category: "x".into(),
        args: vec![],
        applies: String::new(),
        right: None,
    });
    denied(g.register(c));
    assert_eq!(api.calls(), Vec::<String>::new());
}

#[test]
fn registering_is_open_during_init_only() {
    use crate::wit::patina::plugin::types::Contributions;
    let api = Arc::new(Recorder::default());
    let g = Gated::new(pid("p"), api.clone(), allow());
    let empty = || Contributions {
        views: vec![],
        pane_types: vec![],
        bar_items: vec![],
        marks: vec![],
        hovers: vec![],
        menu: vec![],
        commands: vec![],
        bindings: vec![],
        settings: vec![],
    };
    assert_eq!(
        g.register(empty()).unwrap_err().code,
        ErrorCode::Unavailable
    );
    g.set_registering(true);
    g.register(empty()).unwrap();
    g.set_registering(false);
    assert_eq!(
        g.register(empty()).unwrap_err().code,
        ErrorCode::Unavailable
    );
}

#[test]
fn the_interfaces_follow_the_rights() {
    use patina_ids::Right;
    let r = |s: &str| Right(s.to_owned());
    assert_eq!(Iface::of_right(&r("net.fetch")), Some(Iface::Net));
    assert_eq!(Iface::of_right(&r("dock.sidebar")), Some(Iface::Docks));
    assert_eq!(Iface::of_right(&r("pane.read")), Some(Iface::Panes));
    assert_eq!(
        Iface::of_right(&r("events.pane.opened")),
        Some(Iface::Events)
    );
    assert_eq!(Iface::of_right(&r("ui.toast")), Some(Iface::Toast));
    assert_eq!(Iface::of_right(&r("netx")), None);
    assert_eq!(
        Iface::of_import("patina:plugin/net@7.0.0"),
        Some(Iface::Net)
    );
    assert_eq!(Iface::of_import("wasi:io/streams@0.2.0"), None);
    for i in Iface::ALL {
        assert_eq!(
            Iface::of_import(&format!("patina:plugin/{}@7.0.0", i.name())),
            Some(i)
        );
        assert_eq!(Iface::of_right(&r(i.family())), Some(i));
    }
}

#[test]
fn a_panic_in_the_worker_is_reported_and_the_worker_goes_on() {
    let rt = Runtime::start().unwrap();
    load(
        &rt,
        "ok",
        component("", &[]),
        Allowed::default(),
        allow(),
        small(),
    )
    .1
    .unwrap();
    rt.panic_job(&pid("ok"));
    assert_eq!(rt.call(&pid("ok"), Call::Init, WAIT), Ok(Reply::Done));
    assert_eq!(
        rt.call(&pid("nobody"), Call::Init, WAIT),
        Err(CallError::NoPlugin)
    );
}

#[test]
fn a_guest_can_be_used_without_the_runtime() {
    // The engine and clock of the product, no worker: how a test or the Lua glue may use it.
    let engine = crate::wasm::engine().unwrap();
    let _clock = crate::wasm::Clock::start(&engine).unwrap();
    let gated = Arc::new(Gated::new(pid("d"), Arc::new(Recorder::default()), allow()));
    let mut g = WasmGuest::load(
        &engine,
        &component("", &[]),
        &Allowed::default(),
        gated,
        small(),
    )
    .unwrap();
    g.init().unwrap();
}

#[test]
fn timers_have_a_minimum_interval_and_a_count_limit() {
    let api = Arc::new(Recorder::default());
    let g = Gated::new(pid("p"), api.clone(), allow());
    assert_eq!(
        g.timer_start("fast", 999, true).unwrap_err().code,
        ErrorCode::Invalid
    );
    assert_eq!(
        g.timer_start("", 1000, true).unwrap_err().code,
        ErrorCode::Invalid
    );
    for i in 0..crate::limits::MAX_TIMERS {
        g.timer_start(&format!("t{i}"), 1000, true).unwrap();
    }
    // A restart of an existing timer is fine, a ninth is not, a cancel makes room.
    g.timer_start("t0", 5000, false).unwrap();
    assert_eq!(
        g.timer_start("extra", 1000, true).unwrap_err().code,
        ErrorCode::TooLarge
    );
    g.timer_cancel("t1").unwrap();
    g.timer_start("extra", 1000, true).unwrap();
    // A one-shot timer that fired makes room too.
    assert_eq!(
        g.timer_start("more", 1000, true).unwrap_err().code,
        ErrorCode::TooLarge
    );
    g.timer_fired("t0");
    g.timer_start("more", 1000, true).unwrap();
    assert_eq!(
        api.calls()
            .iter()
            .filter(|c| c.starts_with("timer_start"))
            .count(),
        11
    );
}

#[test]
fn the_wit_package_has_the_version_of_the_plugin_api() {
    let wit = include_str!("../../../../wit/patina-plugin.wit");
    let package = format!("package patina:plugin@{}.0.0;", crate::PLUGIN_API);
    assert!(
        wit.lines().any(|l| l == package),
        "{package} is not in the WIT file"
    );
}

#[test]
fn a_compile_that_takes_too_long_is_refused_and_never_holds_the_worker() {
    let rt = Runtime::start().unwrap();
    let bytes = component("", &[("view", VIEW_UNCHANGED)]);
    let (_, r) = load(
        &rt,
        "ok",
        bytes.clone(),
        Allowed::default(),
        allow(),
        Budget::default(),
    );
    r.unwrap();
    // A compile that does not end in time (it cannot be interrupted: it only ends by itself).
    let started = std::time::Instant::now();
    let r = rt.compile_bounded(Duration::from_millis(100), |_| {
        std::thread::sleep(Duration::from_millis(1500));
        Err(LoadError::Invalid("late".to_owned()))
    });
    assert_eq!(r.err(), Some(LoadError::CompileTooLong));
    assert!(started.elapsed() < Duration::from_millis(1200));
    // The worker answers the calls of the plugins that run while the compile goes on ...
    let t = std::time::Instant::now();
    assert_eq!(rt.call(&pid("ok"), Call::Init, WAIT), Ok(Reply::Done));
    assert!(
        t.elapsed() < Duration::from_millis(1000),
        "{:?}",
        t.elapsed()
    );
    // ... no second compile starts meanwhile ...
    let (_, r) = load(
        &rt,
        "second",
        bytes.clone(),
        Allowed::default(),
        allow(),
        Budget::default(),
    );
    assert_eq!(r, Err(LoadError::CompileBusy));
    // ... and one does when the first has ended.
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(50));
        let (_, r) = load(
            &rt,
            "second",
            bytes.clone(),
            Allowed::default(),
            allow(),
            Budget::default(),
        );
        match r {
            Err(LoadError::CompileBusy) => {}
            other => {
                other.unwrap();
                return;
            }
        }
    }
    panic!("the compile never ended");
}

#[test]
fn a_compile_that_panics_frees_the_next_one() {
    let rt = Runtime::start().unwrap();
    let r = rt.compile_bounded(WAIT, |_| panic!("hostile"));
    assert!(matches!(r, Err(LoadError::Invalid(_))));
    let bytes = component("", &[("view", VIEW_UNCHANGED)]);
    let (_, r) = load(
        &rt,
        "ok",
        bytes,
        Allowed::default(),
        allow(),
        Budget::default(),
    );
    r.unwrap();
}

#[test]
fn the_offline_check_ends_by_the_same_time_limit_and_nothing_starts_while_one_is_stuck() {
    use crate::wasm::{bounded_check, check_bounded};
    let started = std::time::Instant::now();
    let r = bounded_check(Duration::from_millis(100), || {
        std::thread::sleep(Duration::from_millis(1500));
        Ok(())
    });
    assert_eq!(r, Err(LoadError::CompileTooLong));
    assert!(started.elapsed() < Duration::from_millis(1200));
    let bytes = component("", &[("view", VIEW_UNCHANGED)]);
    assert_eq!(
        check_bounded(bytes.clone(), Allowed::default(), WAIT),
        Err(LoadError::CompileBusy),
        "no new compile while a stuck one still runs"
    );
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(50));
        match check_bounded(bytes.clone(), Allowed::default(), WAIT) {
            Err(LoadError::CompileBusy) => {}
            other => {
                other.unwrap();
                return;
            }
        }
    }
    panic!("the check never ended");
}

#[test]
fn plugins_that_load_at_the_same_time_are_all_compiled() {
    // Patina starts every enabled plugin at once: none of them may be refused as busy.
    let rt = Runtime::start().unwrap();
    let bytes = component("", &[("view", VIEW_UNCHANGED)]);
    let threads: Vec<_> = (0..6)
        .map(|n| {
            let (rt, bytes) = (rt.clone(), bytes.clone());
            std::thread::spawn(move || {
                load(
                    &rt,
                    &format!("p{n}"),
                    bytes,
                    Allowed::default(),
                    allow(),
                    Budget::default(),
                )
                .1
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap().unwrap();
    }
}
