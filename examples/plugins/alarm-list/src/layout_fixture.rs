// SPDX-License-Identifier: MIT OR Apache-2.0
//! The example's real sidebar answer as a fixture for Patina's own layout tests: the API 5
//! answer to `open` after a fetch of `fixtures/alarms.json` (40 invented alarms), written to
//! `testdata/plugins/alarm-list-layout.json` in Patina's repository, and the same answer with
//! the first item open (`"open": true`) in `alarm-list-layout-open.json`.
//!
//! The files are committed. This test fails when they no longer match what the example sends;
//! run it with `PATINA_BLESS=1` to write them again.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::*;

/// 2026-01-01 01:00 UTC, as in the other tests.
const NOW_MS: u64 = 1_767_229_200_000;

fn answer(call: Value) -> Value {
    let mut request = json!({
        "api": 5, "lang": "en", "now_ms": NOW_MS, "tz": {"name": "Europe/Berlin", "offset_secs": 3600},
        "settings": {"path": "/api/v2/alarms", "interval": 60, "user": "", "input": "journalctl -n 200 -u {source}"}
    });
    for (key, value) in call.as_object().unwrap() {
        request[key] = value.clone();
    }
    serde_json::to_value(handle(&serde_json::from_value(request).unwrap())).unwrap()
}

/// The sidebar answer after a fetch of the 40 alarms of the fixture.
fn sidebar() -> Value {
    store::clear().unwrap();
    answer(json!({"call": "fetched", "for": "start",
        "responses": [{"id": "alarms", "status": 200, "type": "application/json",
                       "body": include_str!("../fixtures/alarms.json")}]}));
    answer(json!({"call": "panel", "panel": "alarms", "event": {"event": "open"}}))
}

/// The first `list` node of a tree.
fn list(node: &mut Value) -> Option<&mut Value> {
    if node["type"] == "list" {
        return Some(node);
    }
    let children = match node.get_mut("children") {
        Some(Value::Array(children)) => children,
        _ => return None,
    };
    children.iter_mut().find_map(list)
}

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/plugins")
}

/// Compares `answer` with the file `name`, or writes it with `PATINA_BLESS=1`.
fn check(name: &str, answer: &Value) {
    let text = serde_json::to_string_pretty(answer).unwrap() + "\n";
    let path = folder().join(name);
    if std::env::var_os("PATINA_BLESS").is_some() {
        std::fs::create_dir_all(folder()).unwrap();
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        kept == text,
        "{} is not what the example sends; run `PATINA_BLESS=1 cargo test -p alarm-list layout_fixture` and commit it",
        path.display()
    );
}

#[test]
fn the_layout_fixtures_of_patina_are_current() {
    let closed = sidebar();
    let mut open = closed.clone();
    let list = list(&mut open["layout"]).expect("the sidebar has a list");
    let items = list["items"].as_array_mut().unwrap();
    assert_eq!(items.len(), 40, "all 40 alarms of the fixture are listed");
    assert!(items[0].get("expand").is_some(), "the first item unfolds");
    items[0]["open"] = json!(true);
    check("alarm-list-layout.json", &closed);
    check("alarm-list-layout-open.json", &open);
}

/// What alarm-list of Patina 2.3.0 stored (`testdata/upgrade/2.3.0`: the last fetch, the
/// filters and the alarms seen) is read by this version: the sidebar opens from it at once,
/// filtered by the saved filters, which show as chips.
#[test]
fn the_store_of_2_3_0_is_read() {
    let file: Value = serde_json::from_str(include_str!(
        "../../../../testdata/upgrade/2.3.0/data/plugin-data/alarm-list/store.json"
    ))
    .unwrap();
    store::clear().unwrap();
    for (key, value) in file["entries"].as_object().unwrap() {
        store::set(key, value.as_str().unwrap()).unwrap();
    }
    let mut open = answer(json!({"call": "panel", "panel": "alarms", "event": {"event": "open"}}));
    let chips = open["layout"]["children"][3].to_string();
    assert!(chips.contains("db-"), "{chips}");
    let list = list(&mut open["layout"]).expect("the sidebar has a list");
    let keys: Vec<&str> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["key"].as_str().unwrap())
        .collect();
    // Severity at least major, younger than 240 minutes, host contains "db-".
    assert_eq!(keys, ["a-1"]);
}
