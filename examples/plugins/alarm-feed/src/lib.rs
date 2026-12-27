// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "alarm-feed": fetches the open alarms from a monitoring server, announces new
//! ones and publishes a summary for other plugins (plugin API 3).
//!
//! Patina calls it once with `start` after loading; it asks the server at once and from then on
//! at every tick of its timer `poll` (every 60 seconds, or what the settings field `interval`
//! says). Each time it answers with one request (with the token: Patina adds the
//! `Authorization` header from the system keyring) and gets the response in a `fetched` call.
//! That answer publishes what it found in its channel `alarms` (full name `alarm-feed.alarms`):
//! `{"count": 2, "hosts": ["cam-7.example.org", …], "worst": "critical"}`, or
//! `{"count": null, "error": "…"}` when there is nothing to count. It also sets the timer again,
//! so a changed interval counts from the next tick on (the same interval keeps the schedule).
//!
//! It keeps the alarms it has seen in its key-value store (`seen`), so it can tell the user
//! about new ones, also after a restart of Patina: a notice in the window and a desktop
//! notification (right `notify`). The first list after the install only fills the store; the
//! header element with the open alarms is the job of the example "alarm-hint".
//!
//! Its settings fields (manifest `[[setting]]`, values in every request): `path` (where the list
//! is on the server), `severity` (alarms below it do not count; alarms without one always do),
//! `hosts` (only alarms of these hosts count; empty: all) and `interval` (seconds between two
//! requests).

use std::collections::BTreeSet;

use patina_plugin_sdk::display::{Desktop, Level, Notice};
use patina_plugin_sdk::{
    store, Action, Call, Fetch, FetchResponse, Request, Response, MAX_CHANNEL_DATA,
};
use serde::Deserialize;
use serde_json::{json, Value};

/// The monitoring server.
const SERVER: &str = "https://alarms.example.com";
/// The path of its list of open alarms, unless the settings name another.
const PATH: &str = "/api/v1/alarms";
/// The severities in rising order (the options of the field `severity`).
const SEVERITIES: [&str; 3] = ["minor", "major", "critical"];
/// The id of the request (and of its response).
const REQUEST: &str = "alarms";
/// The channel of the manifest.
const CHANNEL: &str = "alarms";
/// The plugin's timer.
const TIMER: &str = "poll";
/// Seconds between two requests, unless the settings say otherwise; the manifest's
/// `timer_min_interval` is the shortest.
const INTERVAL: u32 = 60;
const MIN_INTERVAL: u32 = 10;
/// The key of the alarms seen in the last list, in the store.
const SEEN: &str = "seen";
/// The most hosts the summary names (each at most 253 bytes: well within the channel's limit).
const MAX_NAMED: usize = 50;
/// The most hosts a notice names.
const NOTICE_NAMED: usize = 3;

/// What the server answers (other fields are ignored).
#[derive(Deserialize)]
struct Alarms {
    alarms: Vec<Alarm>,
}

#[derive(Deserialize)]
struct Alarm {
    /// The server's id of the alarm, if it has one.
    #[serde(default)]
    id: Option<String>,
    host: String,
    #[serde(default)]
    severity: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

impl Alarm {
    /// What tells this alarm from the others: its id, else its host and text.
    fn key(&self) -> String {
        match &self.id {
            Some(id) => id.clone(),
            None => format!("{}|{}", self.host, self.text.as_deref().unwrap_or_default()),
        }
    }

    /// Its place in [`SEVERITIES`], if it has one this plugin knows.
    fn rank(&self) -> Option<usize> {
        let name = self.severity.as_deref()?;
        SEVERITIES.iter().position(|known| *known == name)
    }
}

pub fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Start | Call::Timer(TIMER) => Response::fetch(
            vec![Fetch::get(REQUEST, &url(request))
                .secret()
                .header("accept", "application/json")],
            None,
        ),
        Call::Fetched("start" | "timer") => {
            let filter = Filter::of(request);
            let (data, news) = match counted(request.response(REQUEST), &filter) {
                Ok(alarms) => (summary(&alarms), news(&alarms, request.german())),
                Err(error) => (failed(error), Vec::new()),
            };
            Response::publish(CHANNEL, data)
                .with_actions(news)
                .timer(TIMER, interval(request))
        }
        // Every other call: nothing to do (this plugin has no other rights).
        _ => Response::empty(),
    }
}

/// The list of open alarms at the path of the settings (Patina checked it: a path of letters,
/// digits and `/_.-` only).
fn url(request: &Request) -> String {
    let path = request
        .setting_text("path")
        .filter(|path| path.starts_with('/'))
        .unwrap_or(PATH);
    format!("{SERVER}{path}?state=open")
}

/// The seconds between two requests, from the settings.
fn interval(request: &Request) -> u32 {
    request
        .setting_number("interval")
        .and_then(|secs| u32::try_from(secs).ok())
        .map_or(INTERVAL, |secs| secs.max(MIN_INTERVAL))
}

/// Which alarms count, from the settings.
struct Filter<'a> {
    /// The lowest severity that counts (its place in [`SEVERITIES`]).
    severity: usize,
    /// Only alarms of these hosts (by full name or its first part); empty: all.
    hosts: Vec<&'a str>,
}

impl<'a> Filter<'a> {
    fn of(request: &'a Request) -> Self {
        let severity = request
            .setting_text("severity")
            .and_then(|name| SEVERITIES.iter().position(|known| *known == name))
            .unwrap_or(0);
        Self {
            severity,
            hosts: request.setting_list("hosts"),
        }
    }

    fn counts(&self, alarm: &Alarm) -> bool {
        // An alarm without a severity (or one this plugin does not know) always counts.
        let severe = alarm.rank().is_none_or(|rank| rank >= self.severity);
        let short = alarm.host.split('.').next().unwrap_or_default();
        let watched = self.hosts.is_empty()
            || self.hosts.iter().any(|host| {
                host.eq_ignore_ascii_case(&alarm.host) || host.eq_ignore_ascii_case(short)
            });
        severe && watched
    }
}

/// The open alarms that count, or why there are none to count (the `error` of the channel).
fn counted(
    response: Option<&FetchResponse>,
    filter: &Filter<'_>,
) -> Result<Vec<Alarm>, &'static str> {
    let Some(response) = response else {
        return Err("unavailable");
    };
    match (response.status, response.error.as_deref()) {
        (Some(401 | 403), _) => Err("unauthorized"),
        (_, Some("secret-missing" | "secret-unavailable")) => Err("no-token"),
        (_, Some("secret-locked")) => Err("locked"),
        _ => match response.json::<Alarms>().filter(|_| response.ok()) {
            Some(alarms) => Ok(alarms
                .alarms
                .into_iter()
                .filter(|alarm| filter.counts(alarm))
                .collect()),
            None => Err("unavailable"),
        },
    }
}

/// What the channel gets: the number of open alarms that count, their hosts and the highest
/// severity among them (`null`: none has one this plugin knows).
fn summary(alarms: &[Alarm]) -> Value {
    let worst = alarms
        .iter()
        .filter_map(Alarm::rank)
        .max()
        .map(|rank| SEVERITIES[rank]);
    let summary = json!({
        "count": alarms.len(),
        "hosts": named(alarms, MAX_NAMED),
        "worst": worst,
    });
    debug_assert!(summary.to_string().len() <= MAX_CHANNEL_DATA);
    summary
}

fn failed(error: &str) -> Value {
    json!({"count": null, "error": error})
}

/// A notice and a desktop notification for the alarms that were not in the last list, and the
/// list kept for the next time. Nothing for the first list (no list kept yet): that would
/// announce every alarm that is open at the install. Without a store (a policy turned it off)
/// the plugin cannot tell what is new and stays quiet.
fn news(alarms: &[Alarm], german: bool) -> Vec<Action> {
    let Ok(before) = store::get_json::<BTreeSet<String>>(SEEN) else {
        return Vec::new();
    };
    let now: BTreeSet<String> = alarms.iter().map(Alarm::key).collect();
    // A full store only costs the news of the next time; the alarms are published anyway.
    let _ = store::set_json(SEEN, &now);
    let Some(before) = before else {
        return Vec::new();
    };
    let new: Vec<&Alarm> = alarms
        .iter()
        .filter(|alarm| !before.contains(&alarm.key()))
        .collect();
    if new.is_empty() {
        return Vec::new();
    }
    let level = match new.iter().filter_map(|alarm| alarm.rank()).max() {
        Some(2) => Level::Error,
        Some(1) => Level::Warning,
        _ => Level::Info,
    };
    let title = match (german, new.len()) {
        (false, 1) => "1 new alarm".to_owned(),
        (false, n) => format!("{n} new alarms"),
        (true, 1) => "1 neuer Alarm".to_owned(),
        (true, n) => format!("{n} neue Alarme"),
    };
    let mut hosts: Vec<&str> = named(&new, NOTICE_NAMED + 1)
        .into_iter()
        .map(|host| host.split('.').next().unwrap_or(host))
        .collect();
    if hosts.len() > NOTICE_NAMED {
        hosts.truncate(NOTICE_NAMED);
        hosts.push("…");
    }
    let hosts = hosts.join(", ").replace(", …", " …");
    let text = if hosts.is_empty() {
        title.clone()
    } else {
        format!("{title}: {hosts}")
    };
    vec![
        Action::Notice(Notice::new(&text, level).secs(10)),
        Action::Notify(Desktop { title, body: hosts }),
    ]
}

/// The hosts of the alarms, each once, at most `max`; names that cannot be host names are left
/// out (Patina checks the ones a plugin offers for quick connect again).
fn named<A: std::borrow::Borrow<Alarm>>(alarms: &[A], max: usize) -> Vec<&str> {
    let mut hosts: Vec<&str> = Vec::new();
    for alarm in alarms {
        let name = alarm.borrow().host.as_str();
        let fine = !name.is_empty()
            && name.len() <= 253
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if fine && !hosts.contains(&name) {
            hosts.push(name);
            if hosts.len() == max {
                break;
            }
        }
    }
    hosts
}

patina_plugin_sdk::patina_plugin!(handle);

#[cfg(test)]
mod tests {
    use super::*;

    fn fetched(response: &str) -> Request {
        fetched_with(response, "{}")
    }

    fn fetched_with(response: &str, settings: &str) -> Request {
        serde_json::from_str(&format!(
            r#"{{"api":3,"call":"fetched","for":"timer","lang":"en","responses":[{response}],"settings":{settings}}}"#
        ))
        .unwrap()
    }

    /// A list of open alarms with these ids, hosts and severities, as the server sends it.
    fn listed(alarms: &[(&str, &str, &str)]) -> String {
        let alarms: Vec<Value> = alarms
            .iter()
            .map(|(id, host, severity)| json!({"id": id, "host": host, "severity": severity}))
            .collect();
        let body = json!({ "alarms": alarms }).to_string();
        json!({"id": "alarms", "status": 200, "body": body}).to_string()
    }

    /// The data of the publish in `answer`.
    fn published(answer: &Response) -> Value {
        let json = serde_json::to_value(answer).unwrap();
        assert_eq!(json["actions"][0]["publish"]["channel"], CHANNEL, "{json}");
        json["actions"][0]["publish"]["data"].clone()
    }

    #[test]
    fn the_start_and_every_tick_ask_for_the_alarms_with_the_token() {
        let start = Request {
            api: 3,
            call: "start".into(),
            lang: "en".into(),
            ..Request::default()
        };
        let asked = json!({"fetch": [{"id": "alarms", "method": "GET",
            "url": "https://alarms.example.com/api/v1/alarms?state=open",
            "headers": {"accept": "application/json"}, "secret": true}]});
        assert_eq!(serde_json::to_value(handle(&start)).unwrap(), asked);
        let tick = Request {
            call: "timer".into(),
            timer: Some(TIMER.into()),
            ..start.clone()
        };
        assert_eq!(serde_json::to_value(handle(&tick)).unwrap(), asked);
        // The path of the settings.
        let tick = Request {
            settings: [("path".to_owned(), json!("/v2/open"))].into(),
            ..tick
        };
        let json = serde_json::to_value(handle(&tick)).unwrap();
        assert_eq!(
            json["fetch"][0]["url"],
            "https://alarms.example.com/v2/open?state=open"
        );
    }

    #[test]
    fn the_answer_sets_the_timer_of_the_settings() {
        store::clear().unwrap();
        let response = listed(&[]);
        let timers = |settings: &str| {
            serde_json::to_value(handle(&fetched_with(&response, settings))).unwrap()["timers"]
                .clone()
        };
        assert_eq!(timers("{}"), json!([{"name": "poll", "every_secs": 60}]));
        assert_eq!(
            timers(r#"{"interval":300}"#),
            json!([{"name": "poll", "every_secs": 300}])
        );
        // Never below the manifest's timer_min_interval, also when the server failed.
        assert_eq!(
            timers(r#"{"interval":2}"#),
            json!([{"name": "poll", "every_secs": 10}])
        );
        let failed =
            serde_json::to_value(handle(&fetched(r#"{"id":"alarms","error":"timeout"}"#))).unwrap();
        assert_eq!(
            failed["timers"],
            json!([{"name": "poll", "every_secs": 60}])
        );
    }

    #[test]
    fn the_settings_choose_which_alarms_count() {
        store::clear().unwrap();
        let body = json!({"alarms": [
            {"host": "cam-7.example.org", "severity": "minor"},
            {"host": "db-1.example.org", "severity": "critical"},
            {"host": "web-2.example.org"},
            {"host": "db-1.example.org", "severity": "major"},
        ]})
        .to_string();
        let response = json!({"id": "alarms", "status": 200, "body": body}).to_string();
        let data = |settings: &str| published(&handle(&fetched_with(&response, settings)));
        assert_eq!(data("{}")["count"], 4);
        assert_eq!(
            data(r#"{"severity":"major"}"#),
            json!({"count": 3, "hosts": ["db-1.example.org", "web-2.example.org"],
                "worst": "critical"})
        );
        assert_eq!(
            data(r#"{"severity":"critical","hosts":["db-1","cam-7.example.org"]}"#),
            json!({"count": 1, "hosts": ["db-1.example.org"], "worst": "critical"})
        );
        assert_eq!(
            data(r#"{"hosts":["cam-7"]}"#),
            json!({"count": 1, "hosts": ["cam-7.example.org"], "worst": "minor"})
        );
    }

    #[test]
    fn the_open_alarms_are_published_with_their_hosts() {
        store::clear().unwrap();
        let body = json!({"alarms": [
            {"host": "cam-7.example.org", "text": "offline"},
            {"host": "cam-9.example.org", "text": "offline"},
            {"host": "cam-7.example.org", "text": "disk full"},
            {"host": "bad host; rm -rf /", "text": "?"},
        ]})
        .to_string();
        let response =
            json!({"id": "alarms", "status": 200, "type": "application/json", "body": body});
        let data = published(&handle(&fetched(&response.to_string())));
        assert_eq!(
            data,
            json!({"count": 4, "hosts": ["cam-7.example.org", "cam-9.example.org"],
                "worst": null})
        );
        assert_eq!(
            published(&handle(&fetched(&listed(&[])))),
            json!({"count": 0, "hosts": [], "worst": null})
        );
    }

    #[test]
    fn new_alarms_bring_a_notice_and_a_desktop_notification() {
        store::clear().unwrap();
        let actions = |response: &str, lang: &str| {
            let mut request = fetched(response);
            request.lang = lang.into();
            serde_json::to_value(handle(&request)).unwrap()["actions"]
                .as_array()
                .unwrap()[1..]
                .to_vec()
        };
        // The first list after the install only fills the store.
        let first = listed(&[("a1", "cam-7.example.org", "minor")]);
        assert_eq!(actions(&first, "en"), Vec::<Value>::new());
        assert_eq!(
            store::get_json::<Vec<String>>(SEEN).unwrap(),
            Some(vec!["a1".to_owned()])
        );
        // The same list again: nothing new.
        assert_eq!(actions(&first, "en"), Vec::<Value>::new());
        // Two new ones, one critical.
        let more = listed(&[
            ("a1", "cam-7.example.org", "minor"),
            ("a2", "db-1.example.org", "critical"),
            ("a3", "web-2.example.org", "major"),
        ]);
        assert_eq!(
            actions(&more, "en"),
            [
                json!({"notice": {"text": "2 new alarms: db-1, web-2", "level": "error",
                    "secs": 10}}),
                json!({"notify": {"title": "2 new alarms", "body": "db-1, web-2"}}),
            ]
        );
        // A closed alarm that opens again is new again; German texts.
        let again = listed(&[("a1", "cam-7.example.org", "minor")]);
        assert!(actions(&again, "de").is_empty());
        assert_eq!(
            actions(&more, "de")[1],
            json!({"notify": {"title": "2 neue Alarme", "body": "db-1, web-2"}})
        );
        let many: Vec<(String, String)> = (0..6)
            .map(|i| (format!("m{i}"), format!("host-{i}.example.org")))
            .collect();
        let many: Vec<(&str, &str, &str)> = many
            .iter()
            .map(|(id, host)| (id.as_str(), host.as_str(), "unknown"))
            .collect();
        assert_eq!(
            actions(&listed(&many), "de")[0],
            json!({"notice": {"text": "6 neue Alarme: host-0, host-1, host-2 …", "level": "info",
                "secs": 10}})
        );
    }

    #[test]
    fn alarms_without_an_id_are_told_apart_by_host_and_text() {
        store::clear().unwrap();
        let list = |texts: &[&str]| {
            let alarms: Vec<Value> = texts
                .iter()
                .map(|text| json!({"host": "cam-7.example.org", "text": text}))
                .collect();
            let body = json!({ "alarms": alarms }).to_string();
            json!({"id": "alarms", "status": 200, "body": body}).to_string()
        };
        let answer = |texts: &[&str]| serde_json::to_value(handle(&fetched(&list(texts)))).unwrap();
        assert_eq!(answer(&["offline"])["actions"].as_array().unwrap().len(), 1);
        let next = answer(&["offline", "disk full"]);
        assert_eq!(next["actions"][1]["notice"]["text"], "1 new alarm: cam-7");
    }

    #[test]
    fn many_hosts_stay_within_the_channel_limit() {
        store::clear().unwrap();
        let alarms: Vec<Value> = (0..500)
            .map(|i| json!({"host": format!("{}-{i}.example.org", "h".repeat(230))}))
            .collect();
        let body = json!({ "alarms": alarms }).to_string();
        let response = json!({"id": "alarms", "status": 200, "body": body});
        let data = published(&handle(&fetched(&response.to_string())));
        assert_eq!(data["count"], 500);
        assert_eq!(data["hosts"].as_array().unwrap().len(), MAX_NAMED);
        assert!(data.to_string().len() <= MAX_CHANNEL_DATA);
    }

    #[test]
    fn problems_are_published_as_errors_and_keep_what_was_seen() {
        store::clear().unwrap();
        store::set_json(SEEN, &["a1"]).unwrap();
        for (response, error) in [
            (r#"{"id":"alarms","status":401,"body":""}"#, "unauthorized"),
            (
                r#"{"id":"alarms","status":403,"body":"no"}"#,
                "unauthorized",
            ),
            (r#"{"id":"alarms","error":"secret-missing"}"#, "no-token"),
            (
                r#"{"id":"alarms","error":"secret-unavailable"}"#,
                "no-token",
            ),
            (r#"{"id":"alarms","error":"secret-locked"}"#, "locked"),
            (r#"{"id":"alarms","error":"timeout"}"#, "unavailable"),
            (
                r#"{"id":"alarms","status":200,"body":"<html>"}"#,
                "unavailable",
            ),
            (
                r#"{"id":"alarms","status":500,"body":"{\"alarms\":[]}"}"#,
                "unavailable",
            ),
            (
                r#"{"id":"other","status":200,"body":"{\"alarms\":[]}"}"#,
                "unavailable",
            ),
        ] {
            let answer = handle(&fetched(response));
            assert_eq!(
                published(&answer),
                json!({"count": null, "error": error}),
                "{response}"
            );
            assert_eq!(answer.actions.len(), 1, "no news: {response}");
        }
        assert_eq!(
            store::get_json::<Vec<String>>(SEEN).unwrap(),
            Some(vec!["a1".to_owned()])
        );
    }

    #[test]
    fn other_calls_do_nothing() {
        for (call, origin) in [
            ("status", None),
            ("refresh", None),
            ("fetched", Some("command")),
            ("fetched", Some("refresh")),
            ("hosts", None),
            ("timer", None),
        ] {
            let request = Request {
                api: 3,
                call: call.into(),
                for_call: origin.map(str::to_owned),
                ..Request::default()
            };
            assert_eq!(handle(&request), Response::empty(), "{call}");
        }
    }
}
