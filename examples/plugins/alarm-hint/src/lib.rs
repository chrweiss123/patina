// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "alarm-hint": shows what "alarm-feed" publishes (plugin API 3).
//!
//! The requests of a plugin carry the channels it may read (`channels`, by full name), so this
//! plugin needs no network and no token: the user approves the channel `alarm-feed.alarms` once.
//! Every `status_interval` seconds it turns the channel into its own element in the header
//! ("3 open alarms: cam-7, cam-9, db-1 …"), red for a critical alarm, copper for a major one,
//! with every host in the tooltip; the hosts with alarms come to quick connect with a badge.
//!
//! Its settings fields: `min-count` (the element shows only from this many open alarms on) and
//! `show-zero` (a green "No open alarms" too).

use patina_plugin_sdk::display::{Header, Tone};
use patina_plugin_sdk::{Call, Host, Request, Response, Severity};
use serde::Deserialize;

/// The channel of the manifest's `reads`.
const FEED: &str = "alarm-feed.alarms";
/// The most hosts the element's text names.
const NAMED: usize = 3;
/// The most hosts its tooltip names (Patina cuts the tooltip to 300 characters anyway).
const TIP_NAMED: usize = 20;

/// What alarm-feed publishes.
#[derive(Deserialize)]
struct Alarms {
    count: Option<u64>,
    #[serde(default)]
    hosts: Vec<String>,
    /// The highest severity of the open alarms (`minor`, `major`, `critical`), if any has one.
    #[serde(default)]
    worst: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

pub fn handle(request: &Request) -> Response {
    let alarms = request
        .channel(FEED)
        .and_then(|data| Alarms::deserialize(data).ok());
    match request.call() {
        Call::Status => {
            Response::header(alarms.and_then(|alarms| element(&alarms, &Shown::of(request))))
        }
        Call::Hosts => Response::hosts(
            alarms
                .map(|alarms| hosts(&alarms, request.german()))
                .unwrap_or_default(),
        ),
        _ => Response::empty(),
    }
}

/// When the element shows, from the settings.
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

/// The header element for `alarms`; `None` takes it away (nothing to show).
fn element(alarms: &Alarms, shown: &Shown) -> Option<Header> {
    let german = shown.german;
    let Some(count) = alarms.count else {
        return Some(
            Header::new(&problem(alarms.error.as_deref(), german), Tone::Warning).icon("alert"),
        );
    };
    if count == 0 && shown.zero {
        let text = if german {
            "Keine offenen Alarme"
        } else {
            "No open alarms"
        };
        return Some(Header::new(text, Tone::Ok).icon("check"));
    }
    if count == 0 || count < shown.min_count {
        return None;
    }
    let text = match (german, count) {
        (false, 1) => "1 open alarm".to_owned(),
        (false, _) => format!("{count} open alarms"),
        (true, 1) => "1 offener Alarm".to_owned(),
        (true, _) => format!("{count} offene Alarme"),
    };
    let tone = match alarms.worst.as_deref() {
        Some("critical") => Tone::Error,
        Some("major") => Tone::Warning,
        _ => Tone::Info,
    };
    let header = Header::new(&text, tone).icon("bell");
    if alarms.hosts.is_empty() {
        return Some(header);
    }
    // Short names in the header: the first part of each host name; full names in the tooltip.
    let mut names: Vec<&str> = alarms
        .hosts
        .iter()
        .take(NAMED)
        .map(|host| short(host))
        .collect();
    if alarms.hosts.len() > NAMED {
        names.push("…");
    }
    let mut tip: Vec<&str> = alarms
        .hosts
        .iter()
        .take(TIP_NAMED)
        .map(String::as_str)
        .collect();
    if alarms.hosts.len() > TIP_NAMED {
        tip.push("…");
    }
    Some(Header {
        text: format!("{text}: {}", names.join(", ")).replace(", …", " …"),
        ..header.tip(&tip.join(", ").replace(", …", " …"))
    })
}

fn short(host: &str) -> &str {
    host.split('.').next().unwrap_or(host)
}

/// The hosts with alarms for quick connect, each with a badge.
fn hosts(alarms: &Alarms, german: bool) -> Vec<Host> {
    let (subtitle, badge) = if german {
        ("Offener Alarm (alarm-feed)", "Alarm")
    } else {
        ("Open alarm (alarm-feed)", "alarm")
    };
    alarms
        .hosts
        .iter()
        .map(|name| {
            Host::new(name)
                .subtitle(subtitle)
                .severity(Severity::Warning, Some(badge))
        })
        .collect()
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
            serde_json::json!({"api": 3, "call": call, "lang": lang, "settings": settings});
        if !data.is_null() {
            json["channels"] = serde_json::json!({FEED: {"data": data, "updated": 1_766_500_000}});
        }
        serde_json::from_value(json).unwrap()
    }

    /// The header element of the answer to a status call (`Null`: taken away).
    fn element_of(lang: &str, data: serde_json::Value) -> serde_json::Value {
        let answer = serde_json::to_value(handle(&request("status", lang, data))).unwrap();
        let actions = answer["actions"].as_array().unwrap();
        assert_eq!(actions.len(), 1, "{answer}");
        assert!(actions[0].get("header").is_some(), "{answer}");
        actions[0]["header"].clone()
    }

    fn hint_of(lang: &str, data: serde_json::Value) -> Option<String> {
        element_of(lang, data)["text"].as_str().map(str::to_owned)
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
    fn the_element_has_the_colour_of_the_worst_alarm_and_every_host_in_its_tooltip() {
        let data = serde_json::json!({"count": 2, "worst": "critical", "hosts": [
            "cam-7.example.org", "db-1.example.org"
        ]});
        assert_eq!(
            element_of("en", data),
            serde_json::json!({"text": "2 open alarms: cam-7, db-1", "icon": "bell",
                "level": "error", "tip": "cam-7.example.org, db-1.example.org"})
        );
        for (worst, level) in [
            (serde_json::json!("major"), "warning"),
            (serde_json::json!("minor"), "info"),
            (serde_json::Value::Null, "info"),
        ] {
            let data = serde_json::json!({"count": 1, "hosts": [], "worst": worst});
            assert_eq!(element_of("en", data)["level"], level);
        }
        let many: Vec<String> = (0..25).map(|i| format!("h{i}.example.org")).collect();
        let tip = element_of("en", serde_json::json!({"count": 25, "hosts": many}))["tip"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(tip.starts_with("h0.example.org, h1.example.org, "));
        assert!(tip.ends_with("h19.example.org …"), "{tip}");
        let problem = element_of("en", serde_json::json!({"count": null, "error": "locked"}));
        assert_eq!(
            (&problem["level"], &problem["icon"]),
            (&serde_json::json!("warning"), &serde_json::json!("alert"))
        );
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
            answer["actions"][0]["header"]["text"]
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
        let green = handle(&request_with(
            "status",
            "en",
            zero.clone(),
            with_zero.clone(),
        ));
        assert_eq!(
            serde_json::to_value(green).unwrap()["actions"][0]["header"]["level"],
            "ok"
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
        let hosts = handle(&request("hosts", "en", data.clone())).hosts.unwrap();
        let names: Vec<&str> = hosts.iter().map(|host| host.name.as_str()).collect();
        assert_eq!(names, ["cam-7.example.org", "db-1.example.org"]);
        assert_eq!(
            serde_json::to_value(&hosts[0]).unwrap(),
            serde_json::json!({"name": "cam-7.example.org", "subtitle": "Open alarm (alarm-feed)",
                "severity": "warning", "badge": "alarm"})
        );
        let german = handle(&request("hosts", "de", data)).hosts.unwrap();
        assert_eq!(german[1].badge.as_deref(), Some("Alarm"));
        let none = handle(&request("hosts", "en", serde_json::Value::Null));
        assert_eq!(none.hosts, Some(Vec::new()));
    }
}
