// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "alarm-feed": fetches the open alarms from a monitoring server and publishes a
//! summary for other plugins (plugin API 2).
//!
//! Every `refresh_interval` seconds Patina sends a `refresh` call; the plugin answers with one
//! request (with the token: Patina adds the `Authorization` header from the system keyring) and
//! gets the response in a `fetched` call. It publishes what it found in its channel `alarms`
//! (full name `alarm-feed.alarms`): `{"count": 2, "hosts": ["cam-7.example.org", …]}`, or
//! `{"count": null, "error": "…"}` when there is nothing to count. It never shows anything
//! itself.

use patina_plugin_sdk::{Call, Fetch, FetchResponse, Request, Response, MAX_CHANNEL_DATA};
use serde::Deserialize;
use serde_json::{json, Value};

/// The server's list of open alarms.
const URL: &str = "https://alarms.example.com/api/v1/alarms?state=open";
/// The id of the request (and of its response).
const REQUEST: &str = "alarms";
/// The channel of the manifest.
const CHANNEL: &str = "alarms";
/// The most hosts the summary names (each at most 253 bytes: well within the channel's limit).
const MAX_NAMED: usize = 50;

/// What the server answers (other fields are ignored).
#[derive(Deserialize)]
struct Alarms {
    alarms: Vec<Alarm>,
}

#[derive(Deserialize)]
struct Alarm {
    host: String,
}

pub fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Refresh => Response::fetch(
            vec![Fetch::get(REQUEST, URL)
                .secret()
                .header("accept", "application/json")],
            None,
        ),
        Call::Fetched("refresh") => Response::publish(CHANNEL, summary(request.response(REQUEST))),
        // Every other call: nothing to do (this plugin has no other rights).
        _ => Response::empty(),
    }
}

/// What the channel gets for the response: the number of open alarms and their hosts, or why
/// there is none.
fn summary(response: Option<&FetchResponse>) -> Value {
    let Some(response) = response else {
        return failed("unavailable");
    };
    match (response.status, response.error.as_deref()) {
        (Some(401 | 403), _) => failed("unauthorized"),
        (_, Some("secret-missing" | "secret-unavailable")) => failed("no-token"),
        (_, Some("secret-locked")) => failed("locked"),
        _ => match response.json::<Alarms>().filter(|_| response.ok()) {
            Some(alarms) => {
                let summary = json!({
                    "count": alarms.alarms.len(),
                    "hosts": named(&alarms.alarms),
                });
                debug_assert!(summary.to_string().len() <= MAX_CHANNEL_DATA);
                summary
            }
            None => failed("unavailable"),
        },
    }
}

fn failed(error: &str) -> Value {
    json!({"count": null, "error": error})
}

/// The hosts of the alarms, each once, at most [`MAX_NAMED`]; names that cannot be host names
/// are left out (Patina checks the ones a plugin offers for quick connect again).
fn named(alarms: &[Alarm]) -> Vec<&str> {
    let mut hosts: Vec<&str> = Vec::new();
    for alarm in alarms {
        let name = alarm.host.as_str();
        let fine = !name.is_empty()
            && name.len() <= 253
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if fine && !hosts.contains(&name) {
            hosts.push(name);
            if hosts.len() == MAX_NAMED {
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
        serde_json::from_str(&format!(
            r#"{{"api":2,"call":"fetched","for":"refresh","lang":"en","responses":[{response}]}}"#
        ))
        .unwrap()
    }

    /// The data of the publish in `answer`.
    fn published(answer: &Response) -> Value {
        let json = serde_json::to_value(answer).unwrap();
        assert_eq!(json["actions"][0]["publish"]["channel"], CHANNEL, "{json}");
        json["actions"][0]["publish"]["data"].clone()
    }

    #[test]
    fn a_refresh_asks_for_the_alarms_with_the_token() {
        let request = Request {
            api: 2,
            call: "refresh".into(),
            lang: "en".into(),
            ..Request::default()
        };
        let json = serde_json::to_value(handle(&request)).unwrap();
        assert_eq!(
            json,
            json!({"fetch": [{"id": "alarms", "method": "GET", "url": URL,
                "headers": {"accept": "application/json"}, "secret": true}]})
        );
    }

    #[test]
    fn the_open_alarms_are_published_with_their_hosts() {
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
            json!({"count": 4, "hosts": ["cam-7.example.org", "cam-9.example.org"]})
        );
        let none = json!({"id": "alarms", "status": 200, "body": "{\"alarms\":[]}"});
        assert_eq!(
            published(&handle(&fetched(&none.to_string()))),
            json!({"count": 0, "hosts": []})
        );
    }

    #[test]
    fn many_hosts_stay_within_the_channel_limit() {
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
    fn problems_are_published_as_errors() {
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
            assert_eq!(
                published(&handle(&fetched(response))),
                json!({"count": null, "error": error}),
                "{response}"
            );
        }
    }

    #[test]
    fn other_calls_do_nothing() {
        for (call, origin) in [
            ("status", None),
            ("fetched", Some("command")),
            ("hosts", None),
        ] {
            let request = Request {
                api: 2,
                call: call.into(),
                for_call: origin.map(str::to_owned),
                ..Request::default()
            };
            assert_eq!(handle(&request), Response::empty(), "{call}");
        }
    }
}
