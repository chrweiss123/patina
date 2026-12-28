// SPDX-License-Identifier: GPL-3.0-or-later
//! A plugin with the right `hosts` as a host source for quick connect and the host lists.
//!
//! `load` runs on the registry's background thread and waits for the plugin with a timeout; the
//! answer goes through `api::parse_output`, so every host is a valid ssh target. The request of
//! an API 2 plugin carries the data channels it may read, as every other request of it does.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::actlog::{self, Outcome};
use super::api::{self, Call, Output};
use super::channels::{self, Channels, SharedBoard};
use super::{Caller, Right};
use crate::hosts::extra::Extras;
use crate::hosts::{Host, HostSource};

/// How long a host source waits for its plugin.
pub const TIMEOUT: Duration = Duration::from_secs(5);

/// How the host sources' calls ended, for the app to count them like its own calls: the
/// plugin, and `None` for a good answer or the message and whether it is the plugin's fault.
pub type Outcomes = Arc<Mutex<Vec<(String, Option<(String, bool)>)>>>;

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
    /// The values of its settings fields (its requests carry them).
    settings: Option<Arc<api::SettingsJson>>,
    /// Where it tells how its calls ended (the app logs a failure then).
    outcomes: Option<Outcomes>,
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
            settings: None,
            outcomes: None,
        }
    }

    /// Tells `outcomes` how each call ended (the app counts failures towards suspending it).
    pub fn with_outcomes(mut self, outcomes: Outcomes) -> Self {
        self.outcomes = Some(outcomes);
        self
    }

    /// A failed call: told to the app (which logs it), or logged here.
    fn failed(&self, message: String, failure: bool) -> String {
        match &self.outcomes {
            Some(outcomes) => outcomes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((self.plugin.clone(), Some((message.clone(), failure)))),
            None => self.record(Outcome::Failed, None),
        }
        message
    }

    /// Its requests carry these values of its settings fields.
    pub fn with_settings(mut self, settings: Option<Arc<api::SettingsJson>>) -> Self {
        self.settings = settings;
        self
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
        let Some(board) = &self.board else {
            return Channels::new();
        };
        channels::read_for(board, &self.plugin, &self.readable, |new| {
            self.record_right(Right::ChannelRead, Outcome::Ok, Some(new));
        })
    }

    fn record(&self, outcome: Outcome, count: Option<usize>) {
        self.record_right(Right::Hosts, outcome, count);
    }

    fn record_right(&self, right: Right, outcome: Outcome, count: Option<usize>) {
        actlog::record_now(self.log.as_ref(), &self.plugin, right, None, outcome, count);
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
        self.load_with_extras().map(|(hosts, _)| hosts)
    }

    fn load_with_extras(&self) -> Result<(Vec<Host>, Extras), String> {
        let request = api::request_fitted_git(
            &Call::Hosts,
            self.api,
            crate::i18n::language(),
            self.channels(),
            self.settings.as_deref(),
            None,
        );
        let answer = self
            .caller
            .call(&self.plugin, request, TIMEOUT)
            .map_err(|err| self.failed(err.message(), err.is_plugin_failure()))?;
        match api::parse_output(&Call::Hosts, &answer, &self.plugin, &self.label, self.api) {
            Ok(Output::Hosts {
                hosts,
                dropped,
                mut extras,
            }) => {
                self.record(Outcome::Ok, Some(hosts.len()));
                if let Some(outcomes) = &self.outcomes {
                    outcomes
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((self.plugin.clone(), None));
                }
                if dropped > 0 {
                    self.record(Outcome::Refused, Some(dropped));
                }
                // Subtitles and badges are API 3: an older plugin's hosts stay as they were.
                if self.api < 3 {
                    extras.clear();
                }
                Ok((hosts, extras))
            }
            Ok(_) => Ok((Vec::new(), Extras::new())),
            Err(err) => {
                let failure = matches!(err, api::OutputError::Invalid(_));
                Err(self.failed(err.message(), failure))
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
    fn extras_reach_quick_connect_from_an_api_3_plugin_only() {
        let answer = br#"{"hosts":[{"name":"db1","subtitle":"3 open alarms","severity":"warning"},{"name":"db2"}]}"#;
        for (api, with) in [(1, false), (2, false), (3, true)] {
            let fake = Arc::new(Fake {
                answer: Ok(answer.to_vec()),
                requests: Mutex::new(Vec::new()),
            });
            let source = PluginSource::new("alarms", api, "Alarms", fake, None);
            let (hosts, extras) = source.load_with_extras().unwrap();
            assert_eq!(hosts.len(), 2, "api {api}");
            assert_eq!(hosts, source.load().unwrap());
            let extra = extras.get(&hosts[0]);
            assert_eq!(extra.is_some(), with, "api {api}");
            assert_eq!(extras.len(), usize::from(with));
            if let Some(extra) = extra {
                assert_eq!(extra.subtitle.as_deref(), Some("3 open alarms"));
            }
        }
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
