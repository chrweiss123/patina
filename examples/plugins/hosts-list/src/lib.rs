// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "hosts-list": a host source for quick connect.
//!
//! It answers the `hosts` call with a fixed list. A plugin has no files, no network and no
//! programs, so everything it knows is built into the module; Patina checks every host (a name
//! ssh would take, a valid user) and drops the others.
//!
//! It also answers the `rules` call with one suggested rule for these hosts. The user accepts
//! or dismisses it in Settings → Rules; it never runs anything without asking.

use patina_plugin_sdk::{Call, Host, Request, Response, RuleSuggestion};

/// Name and user of each host.
const HOSTS: [(&str, Option<&str>); 3] = [
    ("web-1.example.org", None),
    ("web-2.example.org", None),
    ("db-1.example.org", Some("postgres")),
];

pub fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Hosts => Response::hosts(
            HOSTS
                .iter()
                .map(|(name, user)| {
                    let host = Host::new(name);
                    match user {
                        Some(user) => host.user(user),
                        None => host,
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
            api: 2,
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
        let rules = handle(&request("rules")).rules.unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].command, "df -h");
        assert_eq!(handle(&request("status")), Response::empty());
    }
}
