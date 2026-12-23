// SPDX-License-Identifier: GPL-3.0-or-later
//! A plugin with the right `hosts` as a host source for quick connect and the host lists.
//!
//! `load` runs on the registry's background thread and waits for the plugin with a timeout; the
//! answer goes through `api::parse_output`, so every host is a valid ssh target. The request of
//! an API 2 plugin carries the data channels it may read, as every other request of it does.

use std::collections::BTreeSet;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use super::actlog::{self, Entry, Outcome};
use super::api::{self, Call, Output};
use super::channels::{Channels, SharedBoard};
use super::{Caller, Right};
use crate::hosts::{Host, HostSource};

/// How long a host source waits for its plugin.
pub const TIMEOUT: Duration = Duration::from_secs(5);

pub struct PluginSource {
    plugin: String,
    /// The plugin's manifest API (requests carry it).
    api: u32,
    id: String,
    label: String,
    caller: Arc<dyn Caller>,
    log: Option<actlog::Shared>,
    /// The data channels, and the ones the plugin may read (full names).
    board: Option<SharedBoard>,
    readable: BTreeSet<String>,
}

impl PluginSource {
    pub fn new(
        plugin: &str,
        api: u32,
        label: &str,
        caller: Arc<dyn Caller>,
        log: Option<actlog::Shared>,
    ) -> Self {
        Self {
            plugin: plugin.to_owned(),
            api,
            id: api::source_id(plugin),
            label: label.to_owned(),
            caller,
            log,
            board: None,
            readable: BTreeSet::new(),
        }
    }

    /// Its requests carry the channels of `readable` (full names) that hold data on `board`.
    pub fn reading(mut self, board: SharedBoard, readable: BTreeSet<String>) -> Self {
        self.board = Some(board);
        self.readable = readable;
        self
    }

    /// The channels for the request; the ones of other plugins with data the plugin did not get
    /// before are logged (`channel.read`, their number).
    fn channels(&self) -> Channels {
        let Some(board) = self.board.as_ref().filter(|_| !self.readable.is_empty()) else {
            return Channels::new();
        };
        let (channels, new) = board
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .for_consumer(&self.plugin, &self.readable);
        if new > 0 {
            self.record_right(Right::ChannelRead, Outcome::Ok, Some(new));
        }
        channels
    }

    fn record(&self, outcome: Outcome, count: Option<usize>) {
        self.record_right(Right::Hosts, outcome, count);
    }

    fn record_right(&self, right: Right, outcome: Outcome, count: Option<usize>) {
        if let Some(log) = &self.log {
            actlog::record(
                log,
                Entry {
                    time: crate::clock::now_secs(),
                    plugin: self.plugin.clone(),
                    right,
                    pane: None,
                    outcome,
                    count: count.map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
                    net: None,
                },
            );
        }
    }
}

impl HostSource for PluginSource {
    fn id(&self) -> &str {
        &self.id
    }

    fn label(&self) -> String {
        self.label.clone()
    }

    fn load(&self) -> Result<Vec<Host>, String> {
        let request = api::request_fitted(
            &Call::Hosts,
            self.api,
            crate::i18n::language(),
            self.channels(),
        );
        let answer = self
            .caller
            .call(&self.plugin, request, TIMEOUT)
            .map_err(|err| {
                self.record(Outcome::Failed, None);
                err.message()
            })?;
        match api::parse_output(&Call::Hosts, &answer, &self.plugin, &self.label) {
            Ok(Output::Hosts { hosts, dropped }) => {
                self.record(Outcome::Ok, Some(hosts.len()));
                if dropped > 0 {
                    self.record(Outcome::Refused, Some(dropped));
                }
                Ok(hosts)
            }
            Ok(_) => Ok(Vec::new()),
            Err(err) => {
                self.record(Outcome::Failed, None);
                Err(err.message())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::CallError;
    use std::sync::Mutex;

    /// Answers every call with a fixed result and remembers the requests.
    struct Fake {
        answer: Result<Vec<u8>, CallError>,
        requests: Mutex<Vec<(String, Vec<u8>)>>,
    }

    impl Caller for Fake {
        fn call(
            &self,
            plugin: &str,
            input: Vec<u8>,
            _timeout: Duration,
        ) -> Result<Vec<u8>, CallError> {
            self.requests
                .lock()
                .unwrap()
                .push((plugin.to_owned(), input));
            self.answer.clone()
        }
    }

    fn make(answer: Result<Vec<u8>, CallError>) -> (PluginSource, Arc<Fake>, actlog::Shared) {
        let fake = Arc::new(Fake {
            answer,
            requests: Mutex::new(Vec::new()),
        });
        let log = actlog::ActionLog::open(None).shared();
        let source = PluginSource::new(
            "hosts-list",
            1,
            "Host list",
            fake.clone(),
            Some(log.clone()),
        );
        (source, fake, log)
    }

    #[test]
    fn hosts_come_from_the_plugin_and_are_logged_without_names() {
        let (source, fake, log) = make(Ok(
            br#"{"hosts":[{"name":"db1"},{"name":"bad host"}]}"#.to_vec()
        ));
        assert_eq!(source.id(), "plugin:hosts-list");
        assert_eq!(source.label(), "Host list");
        let hosts = source.load().unwrap();
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].name, "db1");
        let requests = fake.requests.lock().unwrap();
        assert_eq!(requests[0].0, "hosts-list");
        assert!(String::from_utf8_lossy(&requests[0].1).contains(r#""call":"hosts""#));
        let log = log.lock().unwrap();
        let entries: Vec<_> = log.entries().map(|e| (e.outcome, e.count)).collect();
        assert_eq!(
            entries,
            vec![(Outcome::Ok, Some(1)), (Outcome::Refused, Some(1))]
        );
        assert!(log
            .entries()
            .all(|e| e.right == Right::Hosts && e.pane.is_none()));
    }

    #[test]
    fn the_hosts_request_carries_the_channels_the_plugin_may_read() {
        const FEED: &str = "api = 2\nname = \"feed\"\nversion = \"1\"\nauthor = \"a\"\ndescription = \"d\"\nrights = [\"channel.publish\"]\n\n[[channel]]\nname = \"alarms\"\ndescription = \"Open alarms\"\n\n[[channel]]\nname = \"spare\"\ndescription = \"Spare\"\n";
        let feed = crate::plugin::manifest::parse(FEED).unwrap();
        let board = SharedBoard::default();
        let now = std::time::Instant::now();
        for channel in ["alarms", "spare"] {
            board
                .lock()
                .unwrap()
                .publish(&feed, channel, serde_json::json!({"n": 1}), now, 5)
                .unwrap();
        }
        let fake = Arc::new(Fake {
            answer: Ok(br#"{"hosts":[]}"#.to_vec()),
            requests: Mutex::new(Vec::new()),
        });
        let log = actlog::ActionLog::open(None).shared();
        let readable: BTreeSet<String> = ["feed.alarms".to_owned()].into();
        let source = PluginSource::new(
            "hosts-list",
            2,
            "Host list",
            fake.clone(),
            Some(log.clone()),
        )
        .reading(board.clone(), readable);
        source.load().unwrap();
        source.load().unwrap();
        let requests = fake.requests.lock().unwrap();
        let json: serde_json::Value = serde_json::from_slice(&requests[0].1).unwrap();
        assert_eq!(json["channels"]["feed.alarms"]["data"]["n"], 1);
        assert_eq!(json["channels"]["feed.alarms"]["updated"], 5);
        assert!(json["channels"].get("feed.spare").is_none(), "not approved");
        // Logged once: the second request brings nothing new.
        let log = log.lock().unwrap();
        let reads: Vec<_> = log
            .entries()
            .filter(|e| e.right == Right::ChannelRead)
            .map(|e| (e.outcome, e.count))
            .collect();
        assert_eq!(reads, vec![(Outcome::Ok, Some(1))]);
    }

    #[test]
    fn failures_are_errors_of_the_source() {
        let (source, _, log) = make(Err(CallError::OutOfFuel));
        assert!(source.load().is_err());
        let (bad, _, _) = make(Ok(b"nonsense".to_vec()));
        assert!(bad.load().is_err());
        assert_eq!(
            log.lock().unwrap().entries().next().unwrap().outcome,
            Outcome::Failed
        );
    }
}
