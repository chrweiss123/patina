// SPDX-License-Identifier: GPL-3.0-or-later
//! The whole path with a real plugin: `testdata/plugins/hello7.wasm`, built from
//! `examples/plugins/api7/hello` (see examples/plugins/README.md) with the SDK, wit-bindgen and
//! `componentize`.

use std::sync::Arc;
use std::time::Duration;

use patina_ids::Right;

use super::support::*;
use crate::wit::patina::plugin::types::*;
use crate::{Allowed, Budget, Call, CallError, Gate, LoadError, Reply, Runtime, WasmPlugin};

const WAIT: Duration = Duration::from_secs(60);
const SIZE: ViewSize = ViewSize {
    width: 300,
    height: 400,
};

fn bytes() -> Vec<u8> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/plugins/hello7.wasm");
    std::fs::read(path).expect("testdata/plugins/hello7.wasm")
}

/// The rights of examples/plugins/api7/hello/plugin.toml.
fn rights() -> Vec<Right> {
    [
        "log",
        "ui.toast",
        "store",
        "timer",
        "dock.sidebar",
        "dock.command",
        "dock.statusbar",
    ]
    .into_iter()
    .map(|r| Right(r.to_owned()))
    .collect()
}

fn load(
    rt: &Runtime,
    rights: &[Right],
    gate: Arc<dyn crate::RightGate>,
) -> (Arc<Recorder>, Result<(), LoadError>) {
    let api = Arc::new(Recorder::default());
    let plugin = WasmPlugin {
        bytes: bytes(),
        allowed: Allowed::from_rights(rights),
        api: api.clone(),
        gate,
        budget: Budget::default(),
    };
    let r = rt.load_wasm(&pid("hello"), plugin, WAIT);
    (api, r)
}

fn text_of(t: &Tree) -> String {
    t.nodes
        .iter()
        .filter_map(|n| match &n.kind {
            Kind::Text(t) => Some(t.spans.iter().map(|s| s.text.as_str()).collect::<String>()),
            Kind::Badge(b) => Some(b.text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn hello_registers_shows_a_view_and_greets() {
    let rt = Runtime::start().unwrap();
    let (api, r) = load(&rt, &rights(), allow());
    r.unwrap();
    let id = pid("hello");

    assert_eq!(rt.call(&id, Call::Init, WAIT), Ok(Reply::Done));
    let c = api.registered.lock().unwrap().remove(0);
    assert_eq!(c.views.len(), 1);
    assert_eq!(c.views[0].id, "main");
    assert_eq!(c.commands[0].id, "greet");
    assert_eq!(c.bar_items[0].bar, Bar::StatusBar);

    let Ok(Reply::Tree(TreeChange::Full(tree))) = rt.call(
        &id,
        Call::View {
            id: "main".into(),
            size: SIZE,
        },
        WAIT,
    ) else {
        panic!("no tree")
    };
    assert!(
        text_of(&tree).contains("Greetings: 0"),
        "{}",
        text_of(&tree)
    );

    // The command and the button do the same; the counter lives in the store between calls.
    let cmd = Call::Command {
        id: "greet".into(),
        args: vec![],
    };
    assert_eq!(rt.call(&id, cmd, WAIT), Ok(Reply::Done));
    let click = UiEvent::Click(UiTarget {
        id: "greet".into(),
        item: None,
    });
    assert_eq!(
        rt.call(
            &id,
            Call::Ui {
                view: "main".into(),
                event: click
            },
            WAIT
        ),
        Ok(Reply::Done)
    );
    let Ok(Reply::Tree(TreeChange::Full(tree))) = rt.call(
        &id,
        Call::View {
            id: "status".into(),
            size: SIZE,
        },
        WAIT,
    ) else {
        panic!("no tree")
    };
    assert_eq!(text_of(&tree), "2 greetings");
    let calls = api.calls();
    assert!(calls.contains(&"toast ui.toast".to_owned()), "{calls:?}");
    assert!(
        calls.contains(&"refresh dock.refresh[hello.status]".to_owned()),
        "{calls:?}"
    );
    // An unknown command is the plugin's own error, not a trap.
    let bad = Call::Command {
        id: "nope".into(),
        args: vec![],
    };
    assert!(matches!(rt.call(&id, bad, WAIT), Err(CallError::Plugin(_))));
}

#[test]
fn hello_without_its_dock_rights_cannot_register() {
    let rt = Runtime::start().unwrap();
    // The interfaces are open, but the gate has not granted the dock rights.
    struct NoDocks;
    impl crate::RightGate for NoDocks {
        fn check(&self, _: &patina_ids::PluginId, right: &Right, _: Option<&str>) -> Gate {
            if right.0.starts_with("dock.") {
                Gate::Deny("not granted".into())
            } else {
                Gate::Allow
            }
        }
    }
    let (api, r) = load(&rt, &rights(), Arc::new(NoDocks));
    r.unwrap();
    match rt.call(&pid("hello"), Call::Init, WAIT) {
        Err(CallError::Plugin(e)) => assert_eq!(e.code, ErrorCode::Denied),
        other => panic!("{other:?}"),
    }
    assert!(api.registered.lock().unwrap().is_empty());
}

#[test]
fn hello_does_not_load_without_the_rights_it_imports() {
    let rt = Runtime::start().unwrap();
    // No `store`: the component imports the store interface.
    let fewer: Vec<Right> = rights().into_iter().filter(|r| r.0 != "store").collect();
    let (_, r) = load(&rt, &fewer, allow());
    assert!(
        matches!(
            r,
            Err(LoadError::Import {
                right: Some("store"),
                ..
            })
        ),
        "{r:?}"
    );
}
