// SPDX-License-Identifier: GPL-3.0-or-later
//! Many plugins under load: 32 running plugins answer thousands of commands (typing far above
//! the rate limit, status hints), the host sources are asked a thousand times through the real
//! sandbox, and misbehaving modules (an endless loop, growing memory) are stopped by their
//! limits while everything else keeps working. The action log stays bounded.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{settings, Harness, Spec};
use crate::plugin::actlog::{self, Outcome};
use crate::plugin::api::{self, Call};
use crate::plugin::{fixtures, CallError, Caller, Right};
use crate::plugin_app::{Kind, Msg, Plugins, State};
use crate::plugin_rt::Runtime;
use crate::Message;

pub(crate) const SPEC: Spec = Spec {
    name: "plugin_load",
    rounds: 4,
    budget: Duration::from_secs(120),
    hwm_cap_mib: 1024,
    heap_noise_mib: 0,
    settings,
};

const PLUGINS: usize = 32;
/// The first plugins are host sources, loaded into the sandbox.
const HOST_SOURCES: usize = 4;
const HOSTS: &str = r#"{"hosts":[{"name":"db1.example.org","user":"root"},{"name":"web-2.example.org"},{"name":"10.0.0.7","connect":"tsh"}]}"#;

/// A module that never ends: the fuel budget (or the time limit) stops it.
const ENDLESS: &str = r#"(module
    (memory (export "memory") 1)
    (func (export "patina_alloc") (param i32) (result i32) (i32.const 1024))
    (func (export "patina_call") (param i32 i32) (result i64)
        (loop $forever (br $forever))
        (i64.const 0)))"#;

/// A module that grows its memory until it is refused, then traps.
const GREEDY: &str = r#"(module
    (memory (export "memory") 1)
    (func (export "patina_alloc") (param i32) (result i32) (i32.const 1024))
    (func (export "patina_call") (param i32 i32) (result i64)
        (loop $more
            (br_if $more (i32.ne (memory.grow (i32.const 16)) (i32.const -1))))
        unreachable))"#;

fn name(index: usize) -> String {
    format!("p{index}")
}

fn runtime() -> Result<Arc<Runtime>, String> {
    let runtime = Runtime::start().map_err(|error| error.to_string())?;
    let timeout = Duration::from_secs(30);
    for index in 0..HOST_SOURCES {
        runtime.load(&name(index), fixtures::answer_wasm(HOSTS), timeout)?;
    }
    let wat = |text: &str| wat::parse_str(text).map_err(|error| error.to_string());
    runtime.load("endless", wat(ENDLESS)?, timeout)?;
    runtime.load("greedy", wat(GREEDY)?, timeout)?;
    Ok(Arc::new(runtime))
}

/// The sandbox stops what misbehaves and keeps serving the others.
fn misbehaving(runtime: &Runtime) -> Result<(), String> {
    let request = api::request_json(&Call::Status, 1, crate::i18n::language());
    for plugin in ["endless", "greedy"] {
        let started = Instant::now();
        match runtime.call(plugin, request.clone(), Duration::from_secs(20)) {
            Ok(_) => return Err(format!("the {plugin} module returned")),
            Err(CallError::Timeout) => {
                return Err(format!(
                    "the {plugin} module ran into the time limit, not its own limit"
                ))
            }
            Err(_) if started.elapsed() > Duration::from_secs(15) => {
                return Err(format!(
                    "stopping the {plugin} module took {:?}",
                    started.elapsed()
                ))
            }
            Err(_) => {}
        }
    }
    let hosts = api::request_json(&Call::Hosts, 1, crate::i18n::language());
    runtime
        .call(&name(0), hosts, Duration::from_secs(10))
        .map(|_| ())
        .map_err(|error| format!("after the misbehaving modules: {}", error.message()))
}

pub(crate) fn round(h: &mut Harness, index: usize) -> Result<(), String> {
    let pane = h.focused();
    if index == 0 {
        let runtime = runtime()?;
        misbehaving(&runtime)?;
        let list = (0..PLUGINS)
            .map(|i| {
                let rights: &[&str] = if i < HOST_SOURCES {
                    &["palette", "pane.send", "status", "hosts"]
                } else {
                    &["palette", "pane.send", "status"]
                };
                fixtures::installed(&name(i), rights, &["go"])
            })
            .collect();
        h.app.plugins = Plugins::with(list, runtime);
    }
    let started = Instant::now();
    let replies = h.n(10_000) / SPEC.rounds;
    let send = r#"{"actions":[{"send":{"to":"active","text":"x"}}]}"#;
    let status = r#"{"actions":[{"status":{"text":"busy","secs":1}}]}"#;
    for call in 0..replies {
        let (kind, answer) = if call % 5 == 4 {
            (Kind::Status, status)
        } else {
            (Kind::Command, send)
        };
        let _ = h.app.update(Message::Plugin(Msg::Reply {
            plugin: name(call % PLUGINS),
            load: h.app.plugins.generation,
            kind,
            pane: Some(pane),
            result: Ok(answer.as_bytes().to_vec()),
        }));
        if call % 64 == 0 {
            h.idle(Duration::ZERO)?;
        }
    }
    let log = h.app.plugin_log();
    if log.len() > actlog::KEEP {
        return Err(format!("the action log holds {} entries", log.len()));
    }
    // Every plugin types at most 5 times in 10 s.
    let windows = 1 + started.elapsed().as_secs() / 10;
    let sent = log
        .iter()
        .filter(|entry| entry.right == Right::PaneSend && entry.outcome == Outcome::Sent)
        .filter(|entry| entry.time + 15 >= crate::clock::now_secs())
        .count();
    let allowed = PLUGINS * 5 * windows as usize;
    if sent > allowed {
        return Err(format!("{sent} sends got through (rate limit: {allowed})"));
    }
    // The host sources through the sandbox.
    let queries = h.n(1000) / SPEC.rounds;
    let sources = h.app.plugin_host_sources();
    if sources.len() != HOST_SOURCES {
        return Err(format!(
            "{} host sources, not {HOST_SOURCES}",
            sources.len()
        ));
    }
    for query in 0..queries {
        let hosts = sources[query % sources.len()].load()?;
        if hosts.len() != 3 {
            return Err(format!("a host source gave {} hosts", hosts.len()));
        }
    }
    // A plugin failing again and again is stopped; the others go on.
    let failing = name(PLUGINS - 1);
    for _ in 0..3 {
        let _ = h.app.update(Message::Plugin(Msg::Reply {
            plugin: failing.clone(),
            load: h.app.plugins.generation,
            kind: Kind::Command,
            pane: Some(pane),
            result: Err(CallError::OutOfFuel),
        }));
    }
    let states: Vec<&State> = h
        .app
        .plugins
        .list
        .iter()
        .map(|plugin| &plugin.state)
        .collect();
    if states.last() != Some(&&State::Suspended) {
        return Err(format!("the failing plugin is {:?}", states.last()));
    }
    if states[..PLUGINS - 1]
        .iter()
        .any(|state| **state != State::Running)
    {
        return Err("another plugin stopped too".into());
    }
    // The settings page with all plugins and a full log.
    let view_started = Instant::now();
    let mut page = crate::settings_plugins::State::default();
    page.set_data(h.app.plugin_snapshot());
    drop(crate::settings_plugins::view(&page, &h.app.settings));
    h.note(
        "settings_page_ms",
        (view_started.elapsed().as_secs_f64() * 1000.0)
            .round()
            .into(),
    );
    h.note("log_entries", log.len().into());
    // The typed characters go again; the shell still answers.
    h.run_with(pane, "true", false)
}
