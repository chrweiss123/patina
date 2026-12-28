// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests only: plugins of API 1 and 2 run unchanged under the API 3 code. Each answer goes the
//! way of a real call: the app builds the job (`plugin_job`), the exchange calls the plugin's
//! module in the real runtime, and the bytes come back to the app as the reply of the call. An
//! API 3 plugin beside them shows that what the older ones are refused is really API 3.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Kind, Msg, Plugins};
use crate::hosts::HostSource;
use crate::plugin::actlog::Outcome;
use crate::plugin::api::{self, Call};
use crate::plugin::source::PluginSource;
use crate::plugin::{exchange, fixtures, manifest, net};
use crate::plugin_rt::Runtime;
use crate::{App, Message};

const T: Duration = Duration::from_secs(60);

const V1: &str = "api = 1\nname = \"old\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"API 1.\"\nrights = [\"hosts\", \"snippets\", \"status\"]\n";
const V2: &str = "api = 2\nname = \"net\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"API 2.\"\nrights = [\"hosts\", \"snippets\", \"status\", \"network\"]\n\n[network]\nhosts = [\"alarms.example.com\"]\n";
const V3: &str = "api = 3\nname = \"new\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"API 3.\"\nrights = [\"hosts\", \"snippets\", \"status\", \"notify\"]\n";
/// The older plugins with their APIs.
const OLD: [(&str, u32); 2] = [("old", 1), ("net", 2)];

/// The app with the three plugins, calling them in `runtime`.
fn app(runtime: &Arc<Runtime>) -> App {
    let mut app = crate::test_env::app();
    let caller: Arc<dyn crate::plugin::Caller> = runtime.clone();
    app.plugins = Plugins::with([V1, V2, V3].map(fixtures::installed_from).into(), caller);
    app
}

fn api_of(name: &str) -> u32 {
    OLD.iter()
        .find(|(old, _)| *old == name)
        .map_or(3, |(_, api)| *api)
}

/// Plugin `name` answers `answer` to a call of `kind`, through the job, the exchange and the
/// runtime as a real call; whether the app took the answer (no failure logged for it).
fn answers(app: &mut App, runtime: &Runtime, name: &str, kind: Kind, answer: &str) -> bool {
    let failed = |app: &App| {
        app.plugin_log()
            .iter()
            .filter(|entry| entry.plugin == name && entry.outcome == Outcome::Failed)
            .count()
    };
    let before = failed(app);
    runtime
        .load_with(name, fixtures::answer_wasm(answer), T, api_of(name), None)
        .unwrap();
    let job = app.plugin_job(name, &kind.call()).expect("a job");
    let result = exchange::run(job, runtime, Some(&super::tests::Offline), None);
    let _ = app.update(Message::Plugin(Msg::Reply {
        plugin: name.to_owned(),
        load: app.plugins.generation,
        kind,
        pane: None,
        result,
    }));
    failed(app) == before
}

/// [`answers`] for an answer that is to be refused; an accepted one follows, so refusals in a
/// row never suspend the plugin.
fn refused(app: &mut App, runtime: &Runtime, name: &str, answer: &str) -> bool {
    let refused = !answers(app, runtime, name, Kind::Status, answer);
    assert!(answers(
        app,
        runtime,
        name,
        Kind::Status,
        r#"{"actions":[]}"#
    ));
    refused
}

/// An answer of exactly `len` bytes.
fn padded(len: usize) -> String {
    let head = r#"{"actions":[],"pad":""#;
    let tail = r#""}"#;
    format!("{head}{}{tail}", "x".repeat(len - head.len() - tail.len()))
}

fn status_actions(n: usize) -> String {
    let one = r#"{"status":{"text":"hint"}}"#;
    format!(r#"{{"actions":[{}]}}"#, vec![one; n].join(","))
}

#[test]
fn api_2_plugins_run_unchanged() {
    let runtime = Arc::new(Runtime::start().unwrap());
    let mut app = app(&runtime);

    for (name, api) in OLD {
        // Their ordinary answers: a status hint, snippets, hosts.
        let hint =
            format!(r#"{{"actions":[{{"status":{{"text":"{name}: 2 alarms","secs":30}}}}]}}"#);
        assert!(answers(&mut app, &runtime, name, Kind::Status, &hint));
        assert_eq!(
            app.w.plugin_hint.as_ref().unwrap().text,
            format!("{name}: 2 alarms")
        );
        assert!(answers(
            &mut app,
            &runtime,
            name,
            Kind::Snippets,
            r#"{"snippets":[{"name":"Uptime","text":"uptime"}]}"#
        ));
        assert_eq!(app.plugins.find(name).unwrap().snippets.len(), 1, "{name}");

        // Their limits: four actions and 256 KiB, not one more.
        assert!(answers(
            &mut app,
            &runtime,
            name,
            Kind::Status,
            &status_actions(api::MAX_ACTIONS)
        ));
        assert!(refused(
            &mut app,
            &runtime,
            name,
            &status_actions(api::MAX_ACTIONS + 1)
        ));
        assert!(answers(
            &mut app,
            &runtime,
            name,
            Kind::Status,
            &padded(api::MAX_OUTPUT)
        ));
        assert!(refused(
            &mut app,
            &runtime,
            name,
            &padded(api::MAX_OUTPUT + 1)
        ));

        // API 3 actions are no actions of theirs: the answer is refused, as before API 3.
        for action in [
            r#"{"notice":{"text":"x"}}"#,
            r#"{"header":{"text":"x"}}"#,
            r#"{"notify":{"title":"x"}}"#,
        ] {
            let answer = format!(r#"{{"actions":[{action}]}}"#);
            assert!(
                refused(&mut app, &runtime, name, &answer),
                "{name}: {action}"
            );
            assert!(!refused(&mut app, &runtime, "new", &answer), "{action}");
        }
        // Other API 3 keys of an answer are unknown keys to them, ignored as before: no timer
        // starts and no file is asked for (a status answer of API 3 with `file` is refused).
        let extra = r#"{"actions":[],"timers":[{"name":"poll","every_secs":1}],"file":{"save":{"name":"a.txt","text":"x"}}}"#;
        assert!(answers(&mut app, &runtime, name, Kind::Status, extra));
        assert!(app.plugins.find(name).unwrap().timers.is_empty(), "{name}");

        // Their requests carry nothing new.
        for call in [Call::Status, Call::Snippets] {
            let job = app.plugin_job(name, &call).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&job.request).unwrap();
            assert_eq!(request["api"], api);
            for key in ["now_ms", "tz", "panel", "event", "timer"] {
                assert!(request.get(key).is_none(), "{key} in {request}");
            }
            assert_eq!(job.transfer, net::Transfer::V2);
            assert_eq!(job.budget, net::exchange_budget(2));
        }

        // Host subtitles and severity badges are API 3: their hosts come as before.
        runtime
            .load_with(
                name,
                fixtures::answer_wasm(r#"{"hosts":[{"name":"db1.example.com","user":"ops","subtitle":"Primary","severity":"error"}]}"#),
                T,
                api,
                None,
            )
            .unwrap();
        let source = PluginSource::new(name, api, name, runtime.clone(), None);
        let (hosts, extras) = source.load_with_extras().unwrap();
        assert_eq!(hosts.len(), 1);
        assert!(extras.is_empty(), "{name}");

        // A module that imports the store is refused.
        let store = wat::parse_str(
            r#"(module
                (import "patina" "store_get" (func (param i32 i32) (result i64)))
                (memory (export "memory") 1)
                (func (export "patina_alloc") (param i32) (result i32) (i32.const 1024))
                (func (export "patina_call") (param i32 i32) (result i64) (i64.const 0)))"#,
        )
        .unwrap();
        assert!(runtime.validate_api(store.clone(), T, api).is_err());
        assert!(runtime
            .load_with(name, store.clone(), T, api, None)
            .is_err());
        runtime.validate_api(store, T, 3).unwrap();
    }
    // The API 3 plugin beside them: the same keys do what API 3 says.
    let extra = r#"{"actions":[],"timers":[{"name":"poll","every_secs":1}]}"#;
    assert!(answers(&mut app, &runtime, "new", Kind::Status, extra));
    assert!(!app.plugins.find("new").unwrap().timers.is_empty());
    assert!(answers(
        &mut app,
        &runtime,
        "new",
        Kind::Status,
        &padded(api::MAX_OUTPUT + 1)
    ));
    assert!(!refused(
        &mut app,
        &runtime,
        "new",
        &status_actions(api::MAX_ACTIONS + 1)
    ));
    let job = app.plugin_job("new", &Call::Status).unwrap();
    let request: serde_json::Value = serde_json::from_slice(&job.request).unwrap();
    assert!(request["now_ms"].is_u64() && request["tz"].is_object());

    // An API 2 plugin's requests: 10 a minute.
    let job = app.plugin_job("net", &Call::Refresh).unwrap();
    let mut limiter = job.limiter.lock().unwrap();
    let now = Instant::now();
    assert!((0..net::RATE_MAX).all(|_| limiter.allow(now)));
    assert!(!limiter.allow(now));
    drop(limiter);

    // Every refusal was one answer: all of them still run.
    for name in ["old", "net", "new"] {
        assert_eq!(app.plugins.find(name).unwrap().state, super::State::Running);
    }

    // API 3 manifest keys stay unknown to an API 2 manifest.
    for (key, three) in [
        ("timer_min_interval", "timer_min_interval = 5\n"),
        ("notify", ""),
        (
            "panel",
            "\n[[panel]]\nid = \"alarms\"\ntitle = \"Alarms\"\n",
        ),
    ] {
        let rights = match key {
            "notify" => "rights = [\"status\", \"notify\"]\n",
            "panel" => "rights = [\"status\", \"panel\"]\n",
            _ => "rights = [\"status\"]\n",
        };
        let text = format!(
            "api = 3\nname = \"k\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"K.\"\n{rights}{three}"
        );
        assert!(manifest::parse(&text).is_ok(), "{key}: {text}");
        let two = text.replace("api = 3", "api = 2");
        assert!(manifest::parse(&two).is_err(), "{key} accepted in API 2");
    }
}
