// SPDX-License-Identifier: MIT OR Apache-2.0
//! The handler as Patina calls it: requests as JSON, answers as JSON. The store is the SDK's
//! store in memory (one per test thread).

use serde_json::{json, Value};

use super::*;

/// 2026-01-01 01:00 UTC.
const NOW_MS: u64 = 1_767_229_200_000;

fn request(call: Value) -> Request {
    let mut base = json!({
        "api": 4, "lang": "en", "now_ms": NOW_MS, "tz": {"name": "Europe/Berlin", "offset_secs": 3600},
        "settings": {"path": "/api/v2/alarms", "interval": 60, "user": "", "input": "journalctl -n 200 -u {source}"}
    });
    for (key, value) in call.as_object().unwrap() {
        base[key] = value.clone();
    }
    serde_json::from_value(base).unwrap()
}

fn answer(call: Value) -> Value {
    serde_json::to_value(handle(&request(call))).unwrap()
}

/// The `fetched` call of a background fetch with `body` as the server's answer.
fn fetched(origin: &str, body: &str) -> Value {
    json!({"call": "fetched", "for": origin,
           "responses": [{"id": "alarms", "status": 200, "type": "application/json", "body": body}]})
}

fn fixture() -> &'static str {
    include_str!("../fixtures/alarms.json")
}

#[test]
fn start_timer_and_command_fetch_the_list_with_the_token() {
    store::clear().unwrap();
    for call in [
        json!({"call": "start"}),
        json!({"call": "timer", "timer": "poll"}),
        json!({"call": "command", "command": "refresh"}),
    ] {
        let answer = answer(call);
        assert_eq!(
            answer["fetch"],
            json!([{"id": "alarms", "method": "GET", "url": "https://alarms.example.com/api/v2/alarms",
                    "headers": {"accept": "application/json"}, "secret": true}])
        );
        assert!(
            answer.get("timers").is_none(),
            "an answer with requests holds nothing else"
        );
    }
    assert_eq!(answer(json!({"call": "timer", "timer": "old"})), json!({}));
}

#[test]
fn a_fetch_sets_the_header_tells_new_critical_alarms_once_and_keeps_the_timer() {
    store::clear().unwrap();
    let first = answer(fetched("start", fixture()));
    assert_eq!(first["timers"], json!([{"name": "poll", "every_secs": 60}]));
    let actions = first["actions"].as_array().unwrap();
    assert_eq!(actions[0]["header"]["text"], "Alarms");
    assert_eq!(
        actions[0]["header"]["counters"],
        json!([{"count": 2, "color": "danger"}, {"count": 2, "color": "orange"}])
    );
    assert!(actions[0]["header"]["tip"]
        .as_str()
        .unwrap()
        .starts_with("2 critical · 2 major\n"));
    assert_eq!(
        first["status_bar"],
        json!([{"text": "fetched 02:00", "level": "ok"}])
    );
    assert_eq!(actions[0]["header"]["level"], "error");
    assert_eq!(actions[0]["header"]["click"], json!({"panel": "alarms"}));
    assert_eq!(
        actions[1]["notice"]["text"],
        "2 new critical alarms: db-1.example.com, db-2.example.com"
    );
    assert_eq!(actions[1]["notice"]["action"]["panel"], "alarms");
    // Kept in the store: the list and what was seen.
    assert_eq!(load_cache().alarms.len(), 6);
    assert_eq!(load_cache().fetched_ms, NOW_MS);
    assert_eq!(
        store::get_json::<Vec<String>>(SEEN).unwrap().unwrap(),
        ["a-1001", "a-1002"]
    );
    // The next tick: the same alarms are not new.
    let again = answer(fetched("timer", fixture()));
    assert_eq!(again["actions"].as_array().unwrap().len(), 1);
    // The settings changed the interval: the timer follows (never below the manifest's minimum).
    let mut call = fetched("timer", fixture());
    call["settings"] = json!({"interval": 5});
    assert_eq!(answer(call)["timers"][0]["every_secs"], 15);
}

#[test]
fn a_failed_fetch_keeps_the_last_list_and_says_why() {
    store::clear().unwrap();
    answer(fetched("start", fixture()));
    let failed = answer(json!({"call": "fetched", "for": "timer",
                               "responses": [{"id": "alarms", "error": "timeout"}]}));
    assert_eq!(
        failed["status_bar"],
        json!([{"text": "fetch failed", "level": "warning", "tip": "timeout"}])
    );
    let header = &failed["actions"][0]["header"];
    assert_eq!(
        header["level"], "error",
        "the alarms of the last fetch still count"
    );
    assert!(header["tip"]
        .as_str()
        .unwrap()
        .ends_with("Last fetch failed: timeout"));
    assert_eq!(load_cache().alarms.len(), 6);
    let broken = answer(fetched("timer", "{\"alarms\": 1}"));
    assert!(broken["actions"][0]["header"]["tip"]
        .as_str()
        .unwrap()
        .contains("Last fetch failed: invalid type"));
}

#[test]
fn the_sidebar_shows_the_kept_list_and_its_row_actions_open_hosts_and_fill_the_input() {
    store::clear().unwrap();
    let empty = answer(json!({"call": "panel", "panel": "alarms", "event": {"event": "open"}}));
    assert_eq!(
        empty["panel"][3]["rows"],
        json!([]),
        "no rows before the first fetch"
    );
    answer(fetched("start", fixture()));
    let open = answer(json!({"call": "panel", "panel": "alarms", "event": {"event": "open"}}));
    assert_eq!(
        open["panel"][1],
        json!({"type": "tiles", "items": [
            {"label": "Critical", "value": "2", "color": "danger"},
            {"label": "Major", "value": "2", "color": "orange"},
            {"label": "Minor", "value": "1", "color": "info"},
            {"label": "Info", "value": "1", "color": "dim"}
        ]})
    );
    let table = &open["panel"][3];
    assert_eq!(table["type"], "table");
    assert_eq!(
        (&table["expandable"], &table["detail_columns"]),
        (&json!(true), &json!(2))
    );
    assert_eq!(table["rows"].as_array().unwrap().len(), 6);
    assert_eq!(table["rows"][0]["group"], "Critical");
    assert_eq!(table["rows"][0]["key"], "a-1001");
    let row_action = |row: &str, action: &str| {
        answer(json!({"call": "panel", "panel": "alarms",
                      "event": {"event": "row_action", "table": "alarms", "row": row, "action": action}}))
    };
    assert_eq!(
        row_action("a-1002", "open-host")["actions"],
        json!([{"open_host": {"name": "db-2.example.com"}}])
    );
    assert_eq!(
        row_action("a-1002", "to-input")["actions"],
        json!([{"input": {"text": "journalctl -n 200 -u disk"}}])
    );
    // An alarm that is gone: the list as it is now.
    assert_eq!(
        row_action("a-9999", "open-host")["panel"][3]["rows"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    // "Fetch now" asks the server for the sidebar; its answer is a new table.
    let click = answer(
        json!({"call": "panel", "panel": "alarms", "event": {"event": "click", "id": "fetch"}}),
    );
    assert_eq!(click["fetch"][0]["id"], "alarms");
    let mut call = fetched("panel", fixture());
    call["panel"] = json!("alarms");
    let refreshed = answer(call);
    assert_eq!(refreshed["panel"][3]["rows"].as_array().unwrap().len(), 6);
    assert!(
        refreshed.get("actions").is_none(),
        "a sidebar answer carries no header"
    );
    assert_eq!(
        answer(
            json!({"call": "panel", "panel": "alarms", "event": {"event": "click", "id": "edit"}})
        )["actions"],
        json!([{"open_panel": {"id": "filters"}}])
    );
}

#[test]
fn the_filter_editor_keeps_the_filters_and_the_list_follows() {
    store::clear().unwrap();
    answer(fetched("start", fixture()));
    let editor = answer(json!({"call": "panel", "panel": "filters", "event": {"event": "open"}}));
    assert_eq!(editor["panel"][1]["type"], "form");
    let submit = answer(json!({"call": "panel", "panel": "filters", "event": {
        "event": "form_submit", "form": "filters", "values": {
            "name": "Databases", "min-severity": "minor", "max-age": 0,
            "rules": [{"enabled": true, "invert": false, "value": {"field": "host", "pattern": "db-"}},
                      {"enabled": false, "invert": true, "value": {"field": "text", "pattern": "x"}}]}}}));
    assert_eq!(
        submit["actions"][0],
        json!({"open_panel": {"id": "alarms"}})
    );
    assert!(submit["actions"][1]["header"]["text"].is_string());
    assert_eq!(load_filters().name, "Databases");
    let list = answer(json!({"call": "panel", "panel": "alarms", "event": {"event": "open"}}));
    assert_eq!(list["panel"][3]["rows"].as_array().unwrap().len(), 2);
    assert!(list["panel"][0]["text"]
        .as_str()
        .unwrap()
        .starts_with("2 of 6 · Filter „Databases“: 1 of 2 rules on"));
    // The stored filters survive a cancel (Patina puts the form back itself).
    let cancel = answer(
        json!({"call": "panel", "panel": "filters", "event": {"event": "form_cancel", "form": "filters"}}),
    );
    assert_eq!(cancel, json!({}));
    assert_eq!(load_filters().rules.len(), 2);
}

#[test]
fn export_and_import_go_through_the_file_dialog() {
    store::clear().unwrap();
    let filters = FilterSet {
        name: "Night".to_owned(),
        min_severity: Severity::Major,
        ..FilterSet::default()
    };
    store::set_json(FILTERS_KEY, &filters).unwrap();
    let export = answer(
        json!({"call": "panel", "panel": "filters", "event": {"event": "click", "id": "export"}}),
    );
    assert_eq!(export["file"]["save"]["name"], "alarm-filters.json");
    let text = export["file"]["save"]["text"].as_str().unwrap().to_owned();
    let saved = answer(
        json!({"call": "file", "file": {"op": "save", "result": "saved", "name": "night.json"}}),
    );
    assert_eq!(
        saved["actions"][0]["notice"]["text"],
        "Filters exported to night.json"
    );
    // Import: the dialog asks for JSON files; the file brings the filters back.
    let import = answer(
        json!({"call": "panel", "panel": "filters", "event": {"event": "click", "id": "import"}}),
    );
    assert_eq!(
        import["file"]["open"],
        json!({"extensions": ["json"], "max_bytes": 1_048_576})
    );
    store::clear().unwrap();
    let opened = answer(
        json!({"call": "file", "file": {"op": "open", "result": "opened", "name": "night.json", "text": text}}),
    );
    assert_eq!(opened["actions"][0]["notice"]["level"], "info");
    assert_eq!(opened["actions"][0]["notice"]["action"]["panel"], "filters");
    assert_eq!(load_filters(), filters);
    // Another file is refused with the reason, and nothing changes.
    let wrong = answer(
        json!({"call": "file", "file": {"op": "open", "result": "opened", "name": "x.json", "text": "{}"}}),
    );
    assert_eq!(
        wrong["actions"][0]["notice"]["text"],
        "Not imported x.json: not a filter file of alarm-list"
    );
    assert_eq!(load_filters(), filters);
    let cancelled = answer(json!({"call": "file", "file": {"op": "open", "result": "cancelled"}}));
    assert_eq!(cancelled, json!({}));
}

#[test]
fn a_large_answer_of_about_a_megabyte_is_read_and_kept() {
    store::clear().unwrap();
    let alarms = crate::view::tests::many(4000);
    let body = json!({"alarms": alarms}).to_string();
    assert!(body.len() > 600 << 10, "{} bytes", body.len());
    let answer = answer(fetched("timer", &body));
    assert_eq!(
        answer["actions"][0]["header"]["counters"],
        json!([{"count": 1000, "color": "danger"}, {"count": 1000, "color": "orange"}])
    );
    assert_eq!(load_cache().alarms.len(), 4000);
    let open = super::handle(&request(
        json!({"call": "panel", "panel": "alarms", "event": {"event": "open"}}),
    ));
    let Some(tree) = open.panel else {
        panic!("a tree")
    };
    let json = serde_json::to_vec(&tree).unwrap();
    assert!(json.len() < patina_plugin_sdk::MAX_PANEL_ANSWER);
}

#[test]
fn host_names_in_panes_get_a_card_and_a_menu_entry_from_the_kept_list() {
    store::clear().unwrap();
    let hover = |host: &str| answer(json!({"call": "hover", "host": host}));
    assert_eq!(hover("db-1.example.com"), json!({}), "nothing fetched yet");
    answer(fetched("start", fixture()));
    assert_eq!(
        hover("DB-1.example.com"),
        json!({"card": {"title": "DB-1.example.com", "level": "error", "lines": [
            "1 open alarm", "Critical · postgresql: Replication lag over 5 minutes"
        ]}})
    );
    assert_eq!(hover("web-1.example.com")["card"]["level"], "warning");
    assert_eq!(hover("other.example.com"), json!({}));
    let menu = answer(json!({"call": "menu", "menu": "host-alarms", "on": "host",
                             "live": false, "host": "db-2.example.com"}));
    assert_eq!(
        menu["actions"][0]["notice"]["text"],
        "db-2.example.com: 1 open alarm"
    );
    assert_eq!(menu["actions"][0]["notice"]["action"]["panel"], "alarms");
    assert_eq!(
        answer(json!({"call": "menu", "menu": "other", "on": "pane", "live": false})),
        json!({})
    );
}
