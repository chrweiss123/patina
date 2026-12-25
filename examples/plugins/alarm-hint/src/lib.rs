// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "alarm-hint": shows what "alarm-feed" publishes (plugin API 2).
//!
//! The requests of a plugin carry the channels it may read (`channels`, by full name), so this
//! plugin needs no network and no token: the user approves the channel `alarm-feed.alarms` once.
//! Every `status_interval` seconds it turns the channel into a hint in the header ("3 open
//! alarms: cam-7, cam-9, db-1 …"), and the hosts with alarms come to quick connect.
//!
//! Its settings fields: `min-count` (a hint only from this many open alarms on) and `show-zero`
//! (a hint "No open alarms" too).

use patina_plugin_sdk::{Call, Host, Request, Response};
use serde::Deserialize;

/// The channel of the manifest's `reads`.
const FEED: &str = "alarm-feed.alarms";
/// The most hosts a hint names.
const NAMED: usize = 3;
/// How long a hint stays (a little longer than the status interval, so it does not flicker).
const SECS: u32 = 35;

/// What alarm-feed publishes.
#[derive(Deserialize)]
struct Alarms {
    count: Option<u64>,
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    error: Option<String>,
}

pub fn handle(request: &Request) -> Response {
    let alarms = request
        .channel(FEED)
        .and_then(|data| Alarms::deserialize(data).ok());
    match request.call() {
        Call::Status => match alarms.and_then(|alarms| hint(&alarms, &Shown::of(request))) {
            Some(text) => Response::status(&text, SECS),
            None => Response::empty(),
        },
        Call::Hosts => Response::hosts(
            alarms
                .map(|alarms| alarms.hosts.iter().map(|name| Host::new(name)).collect())
                .unwrap_or_default(),
        ),
        _ => Response::empty(),
    }
}

/// When a hint shows, from the settings.
struct Shown {
    german: bool,
    /// Only from this many open alarms on.
    min_count: u64,
    /// "No open alarms" too.
    zero: bool,
}

impl Shown {
    fn of(request: &Request) -> Self {
        Self {
            german: request.german(),
            min_count: request
                .setting_number("min-count")
                .and_then(|n| u64::try_from(n).ok())
                .unwrap_or(1)
                .max(1),
            zero: request.setting_switch("show-zero").unwrap_or(false),
        }
    }
}

/// The hint for `alarms`, `None` when there is none to show.
fn hint(alarms: &Alarms, shown: &Shown) -> Option<String> {
    let german = shown.german;
    let Some(count) = alarms.count else {
        return Some(problem(alarms.error.as_deref(), german));
    };
    if count == 0 && shown.zero {
        let text = if german {
            "Keine offenen Alarme"
        } else {
            "No open alarms"
        };
        return Some(text.to_owned());
    }
    if count < shown.min_count {
        return None;
    }
    let text = match (german, count) {
        (false, 1) => "1 open alarm".to_owned(),
        (false, _) => format!("{count} open alarms"),
        (true, 1) => "1 offener Alarm".to_owned(),
        (true, _) => format!("{count} offene Alarme"),
    };
    if alarms.hosts.is_empty() {
        return Some(text);
    }
    // Short names: the first part of each host name.
    let mut names: Vec<&str> = alarms
        .hosts
        .iter()
        .take(NAMED)
        .map(|host| host.split('.').next().unwrap_or(host))
        .collect();
    if alarms.hosts.len() > NAMED {
        names.push("…");
    }
    Some(format!("{text}: {}", names.join(", ")).replace(", …", " …"))
}

/// Why alarm-feed has no count.
fn problem(error: Option<&str>, german: bool) -> String {
    let (en, de) = match error {
        Some("unauthorized") => (
            "Alarm feed: the server refused the token",
            "Alarm-Feed: Der Server hat den Token abgelehnt",
        ),
        Some("no-token") => (
            "Alarm feed: no token (Settings → Plugins)",
            "Alarm-Feed: kein Token (Einstellungen → Plugins)",
        ),
        Some("locked") => (
            "Alarm feed: the keyring is locked",
            "Alarm-Feed: Der Schlüsselbund ist gesperrt",
        ),
        _ => (
            "Alarm feed: alarms not available",
            "Alarm-Feed: Alarme nicht verfügbar",
        ),
    };
    let text = if german { de } else { en };
    text.to_owned()
}

patina_plugin_sdk::patina_plugin!(handle);

#[cfg(test)]
mod tests {
    use super::*;

    /// A `call` request in `lang` with `data` in the channel (none for `null`).
    fn request(call: &str, lang: &str, data: serde_json::Value) -> Request {
        request_with(call, lang, data, serde_json::json!({}))
    }

    fn request_with(
        call: &str,
        lang: &str,
        data: serde_json::Value,
        settings: serde_json::Value,
    ) -> Request {
        let mut json =
            serde_json::json!({"api": 2, "call": call, "lang": lang, "settings": settings});
        if !data.is_null() {
            json["channels"] = serde_json::json!({FEED: {"data": data, "updated": 1_766_500_000}});
        }
        serde_json::from_value(json).unwrap()
    }

    fn hint_of(lang: &str, data: serde_json::Value) -> Option<String> {
        let answer = serde_json::to_value(handle(&request("status", lang, data))).unwrap();
        let status = &answer["actions"][0]["status"];
        if !status.is_null() {
            assert_eq!(status["secs"], SECS);
        }
        status["text"].as_str().map(str::to_owned)
    }

    #[test]
    fn open_alarms_become_a_hint_in_english_and_german() {
        let data = serde_json::json!({"count": 5, "hosts": [
            "cam-7.example.org", "cam-9.example.org", "db-1.example.org", "web-2.example.org"
        ]});
        assert_eq!(
            hint_of("en", data.clone()).as_deref(),
            Some("5 open alarms: cam-7, cam-9, db-1 …")
        );
        assert_eq!(
            hint_of("de", data).as_deref(),
            Some("5 offene Alarme: cam-7, cam-9, db-1 …")
        );
        let one = serde_json::json!({"count": 1, "hosts": ["cam-7.example.org"]});
        assert_eq!(
            hint_of("en", one.clone()).as_deref(),
            Some("1 open alarm: cam-7")
        );
        assert_eq!(
            hint_of("de", one).as_deref(),
            Some("1 offener Alarm: cam-7")
        );
        let unnamed = serde_json::json!({"count": 2, "hosts": []});
        assert_eq!(hint_of("en", unnamed).as_deref(), Some("2 open alarms"));
        let long = serde_json::json!({"count": 12345, "hosts": [
            "a-very-long-camera-name-number-one.example.org",
            "a-very-long-camera-name-number-two.example.org",
            "a-very-long-camera-name-number-three.example.org",
            "four.example.org",
        ]});
        let text = hint_of("en", long).unwrap();
        assert!(text.starts_with("12345 open alarms: a-very-long-camera-name-number-one, "));
    }

    #[test]
    fn problems_of_the_feed_are_named() {
        let no_token = serde_json::json!({"count": null, "error": "no-token"});
        assert_eq!(
            hint_of("en", no_token.clone()).as_deref(),
            Some("Alarm feed: no token (Settings → Plugins)")
        );
        assert_eq!(
            hint_of("de", no_token).as_deref(),
            Some("Alarm-Feed: kein Token (Einstellungen → Plugins)")
        );
        let unknown = serde_json::json!({"count": null, "error": "something new"});
        assert_eq!(
            hint_of("en", unknown).as_deref(),
            Some("Alarm feed: alarms not available")
        );
    }

    #[test]
    fn no_alarms_or_no_channel_show_nothing() {
        assert_eq!(
            hint_of("en", serde_json::json!({"count": 0, "hosts": []})),
            None
        );
        assert_eq!(hint_of("en", serde_json::Value::Null), None);
        assert_eq!(hint_of("en", serde_json::json!("not the format")), None);
    }

    #[test]
    fn the_settings_choose_when_a_hint_shows() {
        let hint = |data: serde_json::Value, lang: &str, settings: serde_json::Value| {
            let answer = handle(&request_with("status", lang, data, settings));
            let answer = serde_json::to_value(answer).unwrap();
            answer["actions"][0]["status"]["text"]
                .as_str()
                .map(str::to_owned)
        };
        let two = serde_json::json!({"count": 2, "hosts": []});
        let zero = serde_json::json!({"count": 0, "hosts": []});
        let from_three = serde_json::json!({"min-count": 3});
        assert_eq!(hint(two.clone(), "en", from_three.clone()), None);
        let five = serde_json::json!({"count": 5, "hosts": []});
        assert_eq!(
            hint(five, "en", from_three).as_deref(),
            Some("5 open alarms")
        );
        let with_zero = serde_json::json!({"show-zero": true});
        assert_eq!(
            hint(zero.clone(), "en", with_zero.clone()).as_deref(),
            Some("No open alarms")
        );
        assert_eq!(
            hint(zero, "de", with_zero).as_deref(),
            Some("Keine offenen Alarme")
        );
        // A problem shows whatever the settings say.
        let problem = serde_json::json!({"count": null, "error": "locked"});
        assert!(hint(problem, "en", serde_json::json!({"min-count": 9})).is_some());
    }

    #[test]
    fn the_hosts_with_alarms_come_to_quick_connect() {
        let data =
            serde_json::json!({"count": 3, "hosts": ["cam-7.example.org", "db-1.example.org"]});
        let hosts = handle(&request("hosts", "en", data)).hosts.unwrap();
        let names: Vec<&str> = hosts.iter().map(|host| host.name.as_str()).collect();
        assert_eq!(names, ["cam-7.example.org", "db-1.example.org"]);
        let none = handle(&request("hosts", "en", serde_json::Value::Null));
        assert_eq!(none.hosts, Some(Vec::new()));
    }
}
