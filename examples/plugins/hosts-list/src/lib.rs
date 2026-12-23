// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "hosts-list": a host source for quick connect.
//!
//! It answers the `hosts` call with a fixed list and nothing else. A plugin has no files, no
//! network and no programs, so everything it knows is built into the module; Patina checks every
//! host (a name ssh would take, a valid user) and drops the others.

use patina_plugin_sdk::{Call, Host, Request, Response};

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
        // Every other call: nothing to do (this plugin only has the right "hosts").
        _ => Response::empty(),
    }
}

patina_plugin_sdk::patina_plugin!(handle);

#[cfg(test)]
mod tests {
    use super::*;

    fn request(call: &str) -> Request {
        Request {
            api: 1,
            call: call.into(),
            lang: "en".into(),
            ..Request::default()
        }
    }

    #[test]
    fn answers_the_hosts_call_only() {
        let hosts = handle(&request("hosts")).hosts.unwrap();
        assert_eq!(hosts.len(), 3);
        assert_eq!(hosts[2].user.as_deref(), Some("postgres"));
        assert_eq!(handle(&request("status")), Response::empty());
    }
}
