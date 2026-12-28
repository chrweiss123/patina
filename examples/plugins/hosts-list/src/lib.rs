// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "hosts-list": a host source for quick connect.
//!
//! It answers the `hosts` call with a fixed list. A plugin has no files, no network and no
//! programs, so everything it knows is built into the module; Patina checks every host (a name
//! ssh would take, a valid user) and drops the others. With API 3 each host has a subtitle in
//! quick connect and the host cockpit, and a host can carry a severity badge (here: the
//! database is in maintenance).
//!
//! It also answers the `rules` call with one suggested rule for these hosts. The user accepts
//! or dismisses it in Settings → Rules; it never runs anything without asking.

use patina_plugin_sdk::{Call, Host, Request, Response, RuleSuggestion, Severity};

/// Name, user and subtitle (English, German) of each host.
const HOSTS: [(&str, Option<&str>, &str, &str); 3] = [
    (
        "web-1.example.org",
        None,
        "Web server, Frankfurt",
        "Webserver, Frankfurt",
    ),
    (
        "web-2.example.org",
        None,
        "Web server, Berlin",
        "Webserver, Berlin",
    ),
    (
        "db-1.example.org",
        Some("postgres"),
        "PostgreSQL 17, primary",
        "PostgreSQL 17, primär",
    ),
];

pub fn handle(request: &Request) -> Response {
    let german = request.german();
    match request.call() {
        Call::Hosts => Response::hosts(
            HOSTS
                .iter()
                .map(|(name, user, en, de)| {
                    let host = Host::new(name).subtitle(if german { de } else { en });
                    let host = match user {
                        Some(user) => host.user(user),
                        None => host,
                    };
                    // A badge for the one host that needs attention.
                    if *user == Some("postgres") {
                        let badge = if german { "Wartung" } else { "maintenance" };
                        host.severity(Severity::Info, Some(badge))
                    } else {
                        host
                    }
                })
                .collect(),
        ),
        Call::Rules => Response::rules(vec![disk_full()]),
        // Every other call: nothing to do.
        _ => Response::empty(),
    }
}

/// When a command on one of the hosts reports a full disk, `df -h` goes into the input line.
fn disk_full() -> RuleSuggestion {
    RuleSuggestion::on_output(
        "disk-full",
        "Disk full: suggest df -h",
        "No space left on device",
    )
    .description(
        "When a command on an example host reports a full disk, put df -h into the input line.",
    )
    .german(
        "Platte voll: df -h vorschlagen",
        "Meldet ein Befehl auf einem Beispiel-Host eine volle Platte, steht df -h in der Eingabe.",
    )
    .panes("ssh")
    .hosts(&["*.example.org"])
    .suggest("df -h")
}

patina_plugin_sdk::patina_plugin!(handle);

#[cfg(test)]
mod tests {
    use super::*;

    fn request(call: &str) -> Request {
        Request {
            api: 3,
            call: call.into(),
            lang: "en".into(),
            ..Request::default()
        }
    }

    #[test]
    fn answers_the_hosts_and_the_rules_call() {
        let hosts = handle(&request("hosts")).hosts.unwrap();
        assert_eq!(hosts.len(), 3);
        assert_eq!(hosts[2].user.as_deref(), Some("postgres"));
        assert_eq!(hosts[0].subtitle.as_deref(), Some("Web server, Frankfurt"));
        assert_eq!(hosts[0].severity, None);
        assert_eq!(
            serde_json::to_value(&hosts[2]).unwrap(),
            serde_json::json!({"name": "db-1.example.org", "user": "postgres",
                "subtitle": "PostgreSQL 17, primary", "severity": "info", "badge": "maintenance"})
        );
        let mut german = request("hosts");
        german.lang = "de".into();
        let hosts = handle(&german).hosts.unwrap();
        assert_eq!(hosts[2].badge.as_deref(), Some("Wartung"));
        let rules = handle(&request("rules")).rules.unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].command, "df -h");
        assert_eq!(handle(&request("status")), Response::empty());
    }
}
