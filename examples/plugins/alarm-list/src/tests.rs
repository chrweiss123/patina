// SPDX-License-Identifier: MIT OR Apache-2.0
//! The handler as Patina calls it: requests as JSON, answers as JSON. The store is the SDK's
//! store in memory (one per test thread).

use serde_json::{json, Value};

use super::*;

/// 2026-01-01 01:00 UTC.
const NOW_MS: u64 = 1_767_229_200_000;

fn request(call: Value) -> Request {
    let mut base = json!({
        "api": 5, "lang": "en", "now_ms": NOW_MS, "tz": {"name": "Europe/Berlin", "offset_secs": 3600},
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
        json!([{"count": 1, "color": "purple"}, {"count": 3, "color": "danger"}, {"count": 9, "color": "orange"}])
    );
    assert!(actions[0]["header"]["tip"]
        .as_str()
        .unwrap()
        .starts_with("4 critical · 9 major\n"));
    assert_eq!(
        first["status_bar"],
        json!([{"text": "fetched 02:00", "level": "ok"}])
    );
    assert_eq!(actions[0]["header"]["level"], "error");
    assert_eq!(actions[0]["header"]["click"], json!({"panel": "alarms"}));
    assert_eq!(
        actions[1]["notice"]["text"],
        "4 new critical alarms: db-01.example.com, lb-02.example.com, web-03.example.net, …"
    );
    assert_eq!(actions[1]["notice"]["action"]["panel"], "alarms");
    // Kept in the store: the list and what was seen.
    assert_eq!(load_cache().alarms.len(), 40);
    assert_eq!(load_cache().fetched_ms, NOW_MS);
    assert_eq!(
        store::get_json::<Vec<String>>(SEEN).unwrap().unwrap(),
        ["a-1001", "a-1002", "a-1003", "a-1004"]
    );
    // The next tick: the same alarms are not new (the header, and an open sidebar is read again).
    let again = answer(fetched("timer", fixture()));
    assert_eq!(
        again["actions"],
        json!([again["actions"][0], {"refresh_panel": {"id": "alarms"}}])
    );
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
    assert_eq!(load_cache().alarms.len(), 40);
    let broken = answer(fetched("timer", "{\"alarms\": 1}"));
    assert!(broken["actions"][0]["header"]["tip"]
        .as_str()
        .unwrap()
        .contains("Last fetch failed: invalid type"));
    // The sidebar says so too.
    let open = panel_open();
    assert_eq!(
        open["layout"]["children"][0]["children"][1]["text"],
        "Last fetch failed: invalid type: integer `1`, expected a sequence at line 1 column 12"
    );
}

fn panel_open() -> Value {
    answer(json!({"call": "panel", "panel": "alarms", "event": {"event": "open"}}))
}

fn panel_event(event: Value) -> Value {
    answer(json!({"call": "panel", "panel": "alarms", "event": event}))
}

/// A field of an open item: the label above the value.
fn field(label: &str, value: Value) -> Value {
    json!({"type": "column", "spacing": 2, "children": [
        {"type": "text", "text": label, "dim": true, "small": true}, value]})
}

#[test]
fn the_sidebar_is_a_layout_tree_of_the_kept_list() {
    store::clear().unwrap();
    let empty = panel_open();
    let tree = &empty["layout"];
    assert_eq!(
        tree["children"][4]["items"],
        json!([]),
        "nothing fetched yet"
    );
    assert_eq!(
        tree["children"][0]["children"][0]["children"][2]["text"],
        "· not fetched yet"
    );
    answer(fetched("start", fixture()));
    let open = panel_open();
    let tree = &open["layout"];
    assert_eq!(
        (&tree["type"], &tree["spacing"]),
        (&json!("column"), &json!(10))
    );
    let ids: Vec<&Value> = tree["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| &node["id"])
        .collect();
    assert_eq!(
        ids,
        [
            &json!("head"),
            &json!("tiles"),
            &json!("toolbar"),
            &json!("chips"),
            &json!("alarms")
        ]
    );
    // The header: title, counts, the age of the list, two icon buttons.
    assert_eq!(
        tree["children"][0],
        json!({"type": "column", "id": "head", "spacing": 4, "children": [
            {"type": "row", "spacing": 6, "children": [
                {"type": "text", "text": "Alarms", "bold": true, "large": true},
                {"type": "text", "text": "40 of 40", "dim": true},
                {"type": "since", "at": 1_767_229_200, "prefix": "· updated ", "dim": true},
                {"type": "spacer", "width": "fill"},
                {"type": "button", "id": "refresh", "icon": "refresh"},
                {"type": "button", "id": "settings", "icon": "gear"}]}]})
    );
    assert_eq!(
        tree["children"][1],
        json!({"type": "row", "id": "tiles", "spacing": 6, "children": [
            {"type": "tile", "label": "Emergency", "value": "1", "color": "purple", "width": "fill"},
            {"type": "tile", "label": "Critical", "value": "3", "color": "danger", "width": "fill"},
            {"type": "tile", "label": "Major", "value": "9", "color": "orange", "width": "fill"},
            {"type": "tile", "label": "Minor", "value": "12", "color": "yellow", "width": "fill"},
            {"type": "tile", "label": "Info", "value": "15", "color": "info", "dim": true, "width": "fill"}]})
    );
    assert_eq!(
        tree["children"][2],
        json!({"type": "row", "id": "toolbar", "spacing": 6, "children": [
            {"type": "input", "id": "search", "placeholder": "Search host, message or check …",
             "icon": "search", "value": "", "width": "fill"},
            {"type": "select", "id": "set", "value": "mine", "width": "content", "options": [
                {"value": "mine", "label": "Set: My filters"},
                {"value": "all", "label": "Set: All alarms"}]}]})
    );
    let chips = &tree["children"][3];
    assert_eq!(
        (&chips["wrap"], &chips["spacing"]),
        (&json!(true), &json!(6))
    );
    assert_eq!(
        chips["children"][0],
        json!({"type": "chip", "id": "add-filter", "label": "+ Filter", "dashed": true})
    );
    assert_eq!(
        chips["children"][2]["options"][1],
        json!({"value": "team", "label": "Group: Team"})
    );
    let list = &tree["children"][4];
    assert_eq!(
        (
            &list["type"],
            &list["item_height"],
            &list["spacing"],
            &list["empty"]
        ),
        (&json!("list"), &json!(56), &json!(6), &json!("No alarms."))
    );
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 40);
    // The worst first: the emergency, then the critical alarms by age.
    let keys: Vec<&str> = items[..4]
        .iter()
        .map(|item| item["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["a-1001", "a-1002", "a-1003", "a-1004"]);
    assert_eq!(
        items[0],
        json!({"key": "a-1001",
            "node": {"type": "row", "align": "start", "spacing": 10, "children": [
                {"type": "badge", "text": "5 · Emergency", "color": "purple", "width": 108},
                {"type": "column", "spacing": 2, "width": "fill", "children": [
                    {"type": "text", "wrap": "ellipsis", "spans": [
                        {"text": "db-01.example.com", "bold": true},
                        {"text": "  replication", "dim": true},
                        {"text": "  · escalated", "dim": true, "small": true}]},
                    {"type": "text", "text": "Replication stopped: replica not running", "wrap": "ellipsis"}]},
                {"type": "since", "at": 1_767_229_020, "dim": true, "small": true}]},
            "expand": {"type": "column", "spacing": 10, "children": [
                {"type": "grid", "columns": 3, "spacing": 8, "children": [
                    field("Team", json!({"type": "text", "text": "ops-night"})),
                    field("Assignee", json!({"type": "text", "text": "ops-1"})),
                    field("Escalated to", json!({"type": "text", "text": "ops-night on call"})),
                    field("Monitoring", json!({"type": "text", "text": "monitor"})),
                    field("Site", json!({"type": "text", "text": "site-a"})),
                    field("Since", json!({"type": "since", "at": 1_767_229_020, "prefix": "2026-01-01 01:57 · "}))]},
                {"type": "row", "wrap": true, "spacing": 6, "children": [
                    {"type": "button", "id": "connect", "label": "Connect", "style": "primary"},
                    {"type": "button", "id": "insert-host", "label": "Insert host"},
                    {"type": "button", "id": "insert-message", "label": "Insert message"},
                    {"type": "button", "id": "command", "label": "Command"},
                    {"type": "button", "id": "copy", "label": "All fields"}]}]}})
    );
    // An open alarm without assignee: "nobody"; without a state no "·".
    assert_eq!(
        items[2]["expand"]["children"][0]["children"][1]["children"][1]["text"],
        "– nobody –"
    );
    assert_eq!(
        items[2]["node"]["children"][1]["children"][0]["spans"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // In German.
    let mut call = json!({"call": "panel", "panel": "alarms", "event": {"event": "open"}});
    call["lang"] = json!("de");
    let german = answer(call);
    let tree = &german["layout"];
    assert_eq!(
        tree["children"][0]["children"][0]["children"][1]["text"],
        "40 von 40"
    );
    assert_eq!(
        tree["children"][0]["children"][0]["children"][2]["prefix"],
        "· aktualisiert vor "
    );
    assert_eq!(tree["children"][1]["children"][0]["label"], "Notfall");
    assert_eq!(
        tree["children"][4]["items"][0]["node"]["children"][0]["text"],
        "5 · Notfall"
    );
    assert_eq!(
        tree["children"][4]["items"][0]["expand"]["children"][1]["children"][0]["label"],
        "Verbinden"
    );
}

#[test]
fn the_buttons_of_an_item_open_hosts_fill_the_input_and_copy() {
    store::clear().unwrap();
    answer(fetched("start", fixture()));
    panel_open();
    let click = |id: &str, key: &str| {
        panel_event(json!({"event": "click", "id": id, "list": "alarms", "key": key}))
    };
    assert_eq!(
        click("connect", "a-1002")["actions"],
        json!([{"open_host": {"name": "lb-02.example.com"}}])
    );
    assert_eq!(
        click("insert-host", "a-1002")["actions"],
        json!([{"input": {"text": "lb-02.example.com"}}])
    );
    assert_eq!(
        click("insert-message", "a-1002")["actions"],
        json!([{"input": {"text": "Backend pool web: 0 of 4 servers up"}}])
    );
    assert_eq!(
        click("command", "a-1002")["actions"],
        json!([{"input": {"text": "journalctl -n 200 -u backend_pool"}}])
    );
    let copy = click("copy", "a-1002");
    let text = copy["actions"][0]["copy"]["text"].as_str().unwrap();
    assert!(
        text.starts_with("id: a-1002\nhost: lb-02.example.com\nseverity: critical\n"),
        "{text}"
    );
    // An alarm that is gone: the list as it is now (nothing changed: no list operation).
    let gone = click("connect", "a-9999");
    assert_eq!(gone["update"].as_array().unwrap().len(), 3);
    assert_eq!(
        answer(json!({"call": "panel", "panel": "alarms",
        "event": {"event": "click", "id": "settings"}}))["actions"],
        json!([{"open_settings": {}}])
    );
    assert_eq!(
        panel_event(json!({"event": "click", "id": "add-filter"}))["actions"],
        json!([{"open_panel": {"id": "filters"}}])
    );
}

#[test]
fn refresh_sends_only_the_changed_alarms() {
    store::clear().unwrap();
    answer(fetched("start", fixture()));
    panel_open();
    let click = panel_event(json!({"event": "click", "id": "refresh"}));
    assert_eq!(click["fetch"][0]["id"], "alarms");
    // The server's next answer: a-1040 is closed, a-1020 has a new text, a-2001 is new.
    let mut body: Value = serde_json::from_str(fixture()).unwrap();
    let alarms = body["alarms"].as_array_mut().unwrap();
    alarms.retain(|alarm| alarm["id"] != "a-1040");
    alarms[19]["text"] = json!("Certificate for api.example.net expires in 20 days");
    alarms.push(
        json!({"id": "a-2001", "host": "db-06.example.com", "severity": "info",
                       "source": "backup_job", "text": "Backup finished", "since": 1}),
    );
    let mut call = fetched("panel", &body.to_string());
    call["panel"] = json!("alarms");
    let refreshed = answer(call);
    assert!(refreshed.get("layout").is_none() && refreshed.get("actions").is_none());
    let ops = refreshed["update"].as_array().unwrap();
    assert_eq!(ops.len(), 4);
    assert_eq!(ops[0]["replace"]["id"], "head");
    assert_eq!(
        ops[1]["replace"]["children"][4]["value"], "15",
        "info: one gone, one new"
    );
    assert_eq!(ops[2]["replace"]["id"], "chips");
    assert_eq!(ops[3]["list"], "alarms");
    assert_eq!(ops[3]["remove"], json!(["a-1040"]));
    let upserted: Vec<&str> = ops[3]["upsert"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["key"].as_str().unwrap())
        .collect();
    assert_eq!(upserted, ["a-1020", "a-2001"]);
    assert!(
        ops[3].get("order").is_none(),
        "the new one is the oldest: it goes last"
    );
}

#[test]
fn the_poll_timer_refreshes_an_open_sidebar_with_what_changed() {
    store::clear().unwrap();
    answer(fetched("start", fixture()));
    panel_open();
    // The timer fetches; its answer asks Patina to read the sidebar again.
    let mut body: Value = serde_json::from_str(fixture()).unwrap();
    body["alarms"]
        .as_array_mut()
        .unwrap()
        .retain(|alarm| alarm["id"] != "a-1040");
    let tick = answer(fetched("timer", &body.to_string()));
    let actions = tick["actions"].as_array().unwrap();
    assert_eq!(
        actions.last(),
        Some(&json!({"refresh_panel": {"id": "alarms"}}))
    );
    // Patina's `refresh`: only what changed, no actions of the user's.
    let refreshed = panel_event(json!({"event": "refresh"}));
    assert!(refreshed.get("layout").is_none() && refreshed.get("actions").is_none());
    let ops = refreshed["update"].as_array().unwrap();
    let list = ops.iter().find(|op| op["list"] == "alarms").unwrap();
    assert_eq!(list["remove"], json!(["a-1040"]));
    // Nothing new since: an empty update or none at all, never a whole tree.
    let calm = panel_event(json!({"event": "refresh"}));
    assert!(calm.get("layout").is_none());
}

#[test]
fn search_set_group_and_chips_update_the_list() {
    store::clear().unwrap();
    answer(fetched("start", fixture()));
    store::set_json(
        FILTERS_KEY,
        &FilterSet {
            name: "Night".to_owned(),
            min_severity: alarms::Severity::Major,
            max_age_min: 0,
            rules: vec![],
        },
    )
    .unwrap();
    let open = panel_open();
    let tree = &open["layout"];
    assert_eq!(tree["children"][4]["items"].as_array().unwrap().len(), 13);
    assert_eq!(
        tree["children"][2]["children"][1]["options"][0]["label"],
        "Set: Night"
    );
    assert_eq!(
        tree["children"][3]["children"][0],
        json!({"type": "chip", "id": "f-sev", "label": "Severity ≥ 3 Major", "removable": true})
    );
    // The search: the others are removed, nothing new.
    let search = panel_event(json!({"event": "change", "id": "search", "value": "db-"}));
    let list = &search["update"][3];
    assert_eq!(list["remove"].as_array().unwrap().len(), 11);
    assert!(list.get("upsert").is_none() && list.get("order").is_none());
    assert_eq!(
        search["update"][0]["replace"]["children"][0]["children"][1]["text"],
        "2 of 40"
    );
    assert_eq!(load_view().search, "db-");
    // Grouped by team: the same items in another order.
    let group = panel_event(json!({"event": "change", "id": "group", "value": "team"}));
    assert_eq!(group["update"][3]["order"], json!(["a-1010", "a-1001"]));
    // All alarms: more of them.
    let all = panel_event(json!({"event": "change", "id": "set", "value": "all"}));
    assert!(all["update"][3]["upsert"].as_array().unwrap().len() == 3);
    assert_eq!(
        all["update"][2]["replace"]["children"][0]["id"], "add-filter",
        "no filter chips"
    );
    // The ✕ of the severity chip: the filter is off and kept so; much changed, the whole tree.
    panel_event(json!({"event": "change", "id": "set", "value": "mine"}));
    panel_event(json!({"event": "change", "id": "search", "value": ""}));
    let removed = panel_event(json!({"event": "remove", "id": "f-sev"}));
    assert_eq!(load_filters().min_severity, alarms::Severity::Info);
    assert_eq!(
        removed["layout"]["children"][4]["items"]
            .as_array()
            .unwrap()
            .len(),
        40
    );
    // An open always sends the whole tree, with what the user chose.
    let again = panel_open();
    assert_eq!(
        again["layout"]["children"][3]["children"][2]["value"],
        "team"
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
    let list = panel_open();
    let tree = &list["layout"];
    assert_eq!(tree["children"][4]["items"].as_array().unwrap().len(), 4);
    assert_eq!(
        tree["children"][0]["children"][0]["children"][1]["text"],
        "4 of 40"
    );
    let chips: Vec<&Value> = tree["children"][3]["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|chip| &chip["label"])
        .collect();
    assert_eq!(
        chips[..3],
        [
            &json!("Severity ≥ 2 Minor"),
            &json!("Host: db-"),
            &json!("+ Filter")
        ]
    );
    // The ✕ of the rule turns it off; the editor keeps it.
    panel_event(json!({"event": "remove", "id": "f-rule-0"}));
    assert_eq!(load_filters().counts(), (0, 2));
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
        min_severity: alarms::Severity::Major,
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
        json!([{"count": 800, "color": "purple"}, {"count": 800, "color": "danger"}, {"count": 800, "color": "orange"}])
    );
    assert_eq!(load_cache().alarms.len(), 4000);
    let open = super::handle(&request(
        json!({"call": "panel", "panel": "alarms", "event": {"event": "open"}}),
    ));
    let Some(tree) = open.layout else {
        panic!("a tree")
    };
    let json = serde_json::to_vec(&tree).unwrap();
    assert!(json.len() < patina_plugin_sdk::MAX_PANEL_ANSWER);
    let value: Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(
        value["children"][4]["items"].as_array().unwrap().len(),
        crate::sidebar::MAX_SHOWN
    );
}

#[test]
fn host_names_in_panes_get_a_card_and_a_menu_entry_from_the_kept_list() {
    store::clear().unwrap();
    let hover = |host: &str| answer(json!({"call": "hover", "host": host}));
    assert_eq!(hover("db-01.example.com"), json!({}), "nothing fetched yet");
    answer(fetched("start", fixture()));
    assert_eq!(
        hover("DB-01.example.com"),
        json!({"card": {"title": "DB-01.example.com", "level": "error", "lines": [
            "1 open alarm", "Emergency · replication: Replication stopped: replica not running"
        ]}})
    );
    assert_eq!(hover("web-04.example.net")["card"]["level"], "warning");
    assert_eq!(hover("other.example.com"), json!({}));
    let menu = answer(json!({"call": "menu", "menu": "host-alarms", "on": "host",
                             "live": false, "host": "db-02.example.com"}));
    assert_eq!(
        menu["actions"][0]["notice"]["text"],
        "db-02.example.com: 1 open alarm"
    );
    assert_eq!(menu["actions"][0]["notice"]["action"]["panel"], "alarms");
    assert_eq!(
        answer(json!({"call": "menu", "menu": "other", "on": "pane", "live": false})),
        json!({})
    );
}
