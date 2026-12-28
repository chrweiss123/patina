// SPDX-License-Identifier: GPL-3.0-or-later
//! The fetch exchange of one call (plugin API 2): the plugin answers with the requests it wants,
//! Patina checks each one (`net::plan`), makes it (a [`Fetcher`]) and calls the plugin again with
//! the responses (`fetched`), for at most `net::MAX_ROUNDS` calls. The first answer that asks for
//! nothing is the answer of the whole call.
//!
//! Runs on the background thread of the call. Trouble on the network is an answer for the
//! plugin, never a failure of it; breaking the rules of the exchange (a malformed fetch answer,
//! too many rounds) is. Every request is logged with the approved server, the status and the
//! size, never with its path, query, headers or body.
//!
//! A request with `secret` gets one of the plugin's tokens (`[secret]`, or a secret settings
//! field) from the keyring, in the header of the manifest and only to the servers that token is
//! bound to; the plugin never sees it (every token read in the exchange is taken out of each
//! response). A missing token is an answer too, and a [`Note`] for the user.
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::actlog::{self, Entry, NetInfo, Outcome};
use super::api::{self, Call, FetchFor, OutputError, Reply, Response};
use super::channels::Channels;
use super::limits::RateLimit;
use super::net::{self, FetchError, Fetched, Fetcher, HostEntry, RawRequest, SecretRef, TokenRule};
use super::secret::{SecretError, SecretStore, Token};
use super::{CallError, Caller, Right};
use crate::i18n::{tr, Lang};

/// A request is not started with less time left than this (it is answered `timeout`).
const MIN_LEFT: Duration = Duration::from_secs(1);

/// One call of a plugin whose answers may ask for requests.
pub struct Job {
    pub plugin: String,
    /// The plugin's manifest API: an API 1 plugin is called once, as before.
    pub api: u32,
    pub lang: Lang,
    /// The kind of the call (the `for` of its `fetched` calls).
    pub origin: FetchFor,
    /// The command's id, for a command.
    pub command: Option<String>,
    /// The first request (`api::request_json` of the call).
    pub request: Vec<u8>,
    /// How long each call of the plugin may take.
    pub timeout: Duration,
    /// The approved servers (none: every request is refused).
    pub hosts: Vec<HostEntry>,
    /// The time all requests of the exchange share (`net::EXCHANGE_BUDGET`).
    pub budget: Duration,
    /// Set when the plugin is turned off, loses a server or is removed: the exchange ends there.
    pub cancel: Arc<AtomicBool>,
    /// The plugin's requests a minute, shared by all its exchanges (refused ones count too).
    pub limiter: Arc<Mutex<RateLimit>>,
    /// Its tokens: the `[secret]` one and those of its secret settings fields.
    pub secrets: Vec<(SecretRef, Secret)>,
    /// The values of its settings fields, for the `fetched` requests (as the first one has them).
    pub settings: Option<Arc<api::SettingsJson>>,
    /// How its requests are made (the manifest's; used from API 3 on, where a request may set
    /// its own timeouts).
    pub transfer: net::Transfer,
}

/// A token of a plugin as an exchange uses it (the manifest's `[secret]` or a secret field).
pub struct Secret {
    /// The header as the manifest writes it, and what goes before the token there.
    pub header: String,
    pub prefix: String,
    /// The servers it goes to (a request must be approved as well).
    pub hosts: Vec<HostEntry>,
    /// What the token is bound to in the keyring (`secret::key_attr`).
    pub key: String,
    /// Where it is in the keyring (`secret::slot`).
    pub slot: String,
}

/// What the user is to hear of after an exchange (the app says it once per plugin).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Note {
    /// A request was to carry the token, and none is saved.
    SecretMissing,
    /// A request was to carry the token, and the keyring is locked.
    SecretLocked,
    /// A request was to carry the token, and there is no keyring.
    KeyringMissing,
    /// A request was to carry the token, and the keyring failed.
    KeyringFailed,
}

/// How an exchange ended: the plugin's last answer or why there is none, and the notes.
pub struct Ran {
    pub result: Result<Vec<u8>, CallError>,
    pub notes: Vec<Note>,
}

/// Runs the call of `job` through its rounds: the plugin's last answer (read with
/// `api::parse_output` for the original call), or why there is none. Without a `fetcher` every
/// allowed request fails, without `secrets` every request with the token; `log` gets one entry
/// per request.
pub fn execute(
    mut job: Job,
    caller: &dyn Caller,
    fetcher: Option<&dyn Fetcher>,
    secrets: Option<&dyn SecretStore>,
    log: Option<&actlog::Shared>,
) -> Ran {
    let mut tokens = Tokens {
        store: secrets,
        got: BTreeMap::new(),
        notes: Vec::new(),
    };
    let result = rounds(&mut job, caller, fetcher, &mut tokens, log);
    Ran {
        result,
        notes: tokens.notes,
    }
}

/// Tests: [`execute`] without a keyring, the result only.
#[cfg(test)]
pub fn run(
    job: Job,
    caller: &dyn Caller,
    fetcher: Option<&dyn Fetcher>,
    log: Option<&actlog::Shared>,
) -> Result<Vec<u8>, CallError> {
    execute(job, caller, fetcher, None, log).result
}

/// The tokens of one exchange: each read from the keyring for the first request that carries
/// it (by its slot).
struct Tokens<'a> {
    store: Option<&'a dyn SecretStore>,
    got: BTreeMap<String, Result<Token, FetchError>>,
    notes: Vec<Note>,
}

impl Tokens<'_> {
    fn token(&mut self, slot: &str, key: &str) -> Result<Token, FetchError> {
        if let Some(got) = self.got.get(slot) {
            return got.clone();
        }
        let (got, note) = match self.store.map(|store| store.get(slot, key)) {
            Some(Ok(Some(token))) => (Ok(token), None),
            Some(Ok(None)) => (Err(FetchError::SecretMissing), Some(Note::SecretMissing)),
            Some(Err(SecretError::Locked)) => {
                (Err(FetchError::SecretLocked), Some(Note::SecretLocked))
            }
            None | Some(Err(SecretError::Unavailable)) => (
                Err(FetchError::SecretUnavailable),
                Some(Note::KeyringMissing),
            ),
            Some(Err(SecretError::Failed(_))) => (
                Err(FetchError::SecretUnavailable),
                Some(Note::KeyringFailed),
            ),
        };
        // Each note once for the exchange, whichever token it was about.
        if let Some(note) = note.filter(|note| !self.notes.contains(note)) {
            self.notes.push(note);
        }
        self.got.insert(slot.to_owned(), got.clone());
        got
    }

    /// Every token read so far (each response is cleaned of all of them).
    fn read(&self) -> Vec<String> {
        self.got
            .values()
            .filter_map(|got| got.as_ref().ok())
            .map(|token| token.expose().to_owned())
            .collect()
    }
}

/// The rounds of [`execute`].
fn rounds(
    job: &mut Job,
    caller: &dyn Caller,
    fetcher: Option<&dyn Fetcher>,
    tokens: &mut Tokens<'_>,
    log: Option<&actlog::Shared>,
) -> Result<Vec<u8>, CallError> {
    let deadline = Instant::now() + job.budget;
    let mut request = std::mem::take(&mut job.request);
    if job.api < 2 {
        return caller.call(&job.plugin, request, job.timeout);
    }
    let mut round = 1;
    loop {
        if job.cancel.load(Ordering::Relaxed) {
            return Err(CallError::Cancelled);
        }
        let answer = caller.call(&job.plugin, request, job.timeout)?;
        // Cancelled while the plugin was busy: its answer (which may hold what a revoked server
        // sent) is dropped.
        if job.cancel.load(Ordering::Relaxed) {
            return Err(CallError::Cancelled);
        }
        let fetch = match api::parse_fetch(&answer, job.api) {
            Ok(Some(fetch)) => fetch,
            Ok(None) => return Ok(answer),
            Err(OutputError::Invalid(detail) | OutputError::Reported(detail)) => {
                return Err(CallError::BadOutput(detail))
            }
        };
        if round == net::MAX_ROUNDS {
            return Err(CallError::BadOutput(
                tr("too many rounds of requests").to_owned(),
            ));
        }
        let mut responses = Vec::with_capacity(fetch.requests.len());
        for raw in &fetch.requests {
            if job.cancel.load(Ordering::Relaxed) {
                return Err(CallError::Cancelled);
            }
            responses.push(Response {
                id: raw.id.clone(),
                result: one(job, raw, fetcher, deadline, tokens, log),
            });
        }
        // A token read for a later request of the round may show in an earlier response.
        let read = tokens.read();
        for response in &mut responses {
            if let Ok(reply) = &mut response.result {
                reply.body = scrubbed(std::mem::take(&mut reply.body), &read);
                reply.content_type = scrubbed(std::mem::take(&mut reply.content_type), &read);
                reply.location = reply
                    .location
                    .take()
                    .map(|location| scrubbed(location, &read));
            }
        }
        let call = Call::Fetched {
            origin: job.origin,
            command: job.command.clone(),
            state: fetch.state,
            responses,
        };
        request = fitted(
            call,
            job.api,
            job.lang,
            job.settings.as_deref(),
            input_limit(job.api, &job.transfer),
        );
        round += 1;
    }
}

/// Where the log entries of one request go.
struct Logged<'a> {
    log: Option<&'a actlog::Shared>,
    plugin: &'a str,
    /// The approved server the request named, if any.
    host: Option<HostEntry>,
}

impl Logged<'_> {
    fn write(&self, outcome: Outcome, status: Option<u16>, bytes: usize, token: bool) {
        let Some(log) = self.log else {
            return;
        };
        actlog::record(
            log,
            Entry {
                time: crate::clock::now_secs(),
                plugin: self.plugin.to_owned(),
                right: Right::Network,
                pane: None,
                outcome,
                count: None,
                net: Some(NetInfo {
                    host: self.host.as_ref().map(HostEntry::id),
                    status,
                    bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
                    token,
                }),
                repo: None,
                trusted: None,
            },
        );
    }
}

/// Checks, makes and logs one request.
fn one(
    job: &Job,
    raw: &RawRequest,
    fetcher: Option<&dyn Fetcher>,
    deadline: Instant,
    tokens: &mut Tokens<'_>,
    log: Option<&actlog::Shared>,
) -> Result<Reply, FetchError> {
    let rules: Vec<(SecretRef, TokenRule<'_>)> = job
        .secrets
        .iter()
        .map(|(which, secret)| {
            (
                which.clone(),
                TokenRule {
                    header: &secret.header,
                    hosts: &secret.hosts,
                },
            )
        })
        .collect();
    // API 3: the manifest's transfer with the request's own timeouts (out of range: refused).
    let planned = net::plan(&job.hosts, raw, &rules).and_then(|mut plan| {
        if job.api >= 3 {
            plan.transfer = job.transfer.with_request(raw).ok_or(net::Refused {
                host: Some(plan.host.clone()),
            })?;
        }
        Ok(plan)
    });
    let logged = Logged {
        log,
        plugin: &job.plugin,
        host: match &planned {
            Ok(plan) => Some(plan.host.clone()),
            Err(refused) => refused.host.clone(),
        },
    };
    let now = Instant::now();
    let allowed = job
        .limiter
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .allow(now);
    if !allowed {
        logged.write(Outcome::RateLimited, None, 0, false);
        return Err(FetchError::RateLimited);
    }
    let Ok(plan) = planned else {
        logged.write(Outcome::Refused, None, 0, false);
        return Err(FetchError::Refused);
    };
    // The system policy: a second gate after the approved servers (nothing passes to the
    // fetcher for a server it does not allow).
    if !crate::policy::current().network_target_allowed(&plan.host.name, plan.host.port) {
        logged.write(Outcome::Refused, None, 0, false);
        return Err(FetchError::Refused);
    }
    let left = deadline.saturating_duration_since(now);
    if left < MIN_LEFT {
        logged.write(Outcome::Failed, None, 0, false);
        return Err(FetchError::Timeout);
    }
    // `plan` lets a request carry a token only where the manifest allows it.
    let chosen = job
        .secrets
        .iter()
        .find(|(which, _)| plan.secret.is_some() && *which == plan.secret)
        .map(|(_, secret)| secret);
    let secret = match chosen {
        Some(secret) => match tokens.token(&secret.slot, &secret.key) {
            Ok(token) => Some((secret, token)),
            Err(error) => {
                logged.write(Outcome::Failed, None, 0, false);
                return Err(error);
            }
        },
        None => None,
    };
    let Some(fetcher) = fetcher else {
        logged.write(Outcome::Failed, None, 0, false);
        return Err(FetchError::Failed);
    };
    let header = secret.as_ref().map(|(secret, token)| {
        (
            secret.header.as_str(),
            format!("{}{}", secret.prefix, token.expose()),
        )
    });
    let auth = header.as_ref().map(|(name, value)| (*name, value.as_str()));
    let carried = header.is_some();
    match fetcher.fetch(&plan, auth, left.min(plan.transfer.total)) {
        Ok(fetched) => {
            logged.write(
                Outcome::Ok,
                Some(fetched.status),
                fetched.body.len(),
                carried,
            );
            reply(fetched, job.api, plan.transfer.max_body, &tokens.read())
        }
        Err(error) => {
            logged.write(Outcome::Failed, None, 0, carried);
            Err(error)
        }
    }
}

/// `text` without any of `tokens`.
fn scrubbed(mut text: String, tokens: &[String]) -> String {
    for token in tokens {
        text = net::scrub(&text, token);
    }
    text
}

/// A header value for the plugin: visible ASCII, without the tokens, at most `max` bytes (cut
/// after the tokens are gone, so no part of one can be left).
fn header_value(value: &[u8], max: usize, tokens: &[String]) -> String {
    let text = scrubbed(net::header_text(value, usize::MAX), tokens);
    crate::cleantext::cut_bytes(&text, max).to_owned()
}

/// The largest `fetched` request of an exchange: `api::MAX_INPUT` up to API 2; from API 3 on
/// room for every body of a round at its limit even if escaping doubles it.
fn input_limit(api: u32, transfer: &net::Transfer) -> usize {
    if api >= 3 {
        api::MAX_INPUT + 2 * net::MAX_FETCHES * transfer.max_body
    } else {
        api::MAX_INPUT
    }
}

/// The response as the plugin gets it: UTF-8 text only, every token of the exchange replaced
/// wherever it shows, a body of at most `max_body` bytes that fits the `fetched` request (API 2:
/// `net::MAX_BODY_ESCAPED` as a JSON string; API 3: `fitted` sees to it).
fn reply(
    fetched: Fetched,
    api: u32,
    max_body: usize,
    tokens: &[String],
) -> Result<Reply, FetchError> {
    if fetched.body.len() > max_body {
        return Err(FetchError::TooLarge);
    }
    let body = String::from_utf8(fetched.body).map_err(|_| FetchError::NotText)?;
    let body = scrubbed(body, tokens);
    if api < 3 {
        let escaped = serde_json::to_string(&body).map_or(usize::MAX, |json| json.len());
        if escaped > net::MAX_BODY_ESCAPED {
            return Err(FetchError::TooLarge);
        }
    }
    let location = (300..400)
        .contains(&fetched.status)
        .then(|| header_value(&fetched.location, net::MAX_URL, tokens))
        .filter(|location| !location.is_empty());
    Ok(Reply {
        status: fetched.status,
        content_type: header_value(&fetched.content_type, net::MAX_TYPE, tokens),
        location,
        body,
    })
}

/// The request of `call` (a `fetched` call) in at most `limit` bytes: while it is larger, the
/// largest response left is replaced by the error `too-large`.
fn fitted(
    mut call: Call,
    api: u32,
    lang: Lang,
    settings: Option<&api::SettingsJson>,
    limit: usize,
) -> Vec<u8> {
    loop {
        let request = api::request_json_git(&call, api, lang, &Channels::new(), settings, None);
        if request.len() <= limit {
            return request;
        }
        let Call::Fetched { responses, .. } = &mut call else {
            return request;
        };
        let largest = responses
            .iter_mut()
            .filter_map(|response| {
                let size = match &response.result {
                    Ok(reply) => {
                        reply.body.len()
                            + reply.content_type.len()
                            + reply.location.as_ref().map_or(0, String::len)
                    }
                    Err(_) => return None,
                };
                Some((size, response))
            })
            .max_by_key(|(size, _)| *size);
        match largest {
            Some((_, response)) => response.result = Err(FetchError::TooLarge),
            // Nothing left to drop: the runtime refuses the request as too large.
            None => return request,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::plugin::net::Plan;

    /// A plugin that answers from a script and keeps the requests it got.
    struct Script {
        answers: Mutex<VecDeque<String>>,
        requests: Mutex<Vec<serde_json::Value>>,
    }

    impl Script {
        fn new(answers: &[&str]) -> Self {
            Self {
                answers: Mutex::new(answers.iter().map(|a| (*a).to_owned()).collect()),
                requests: Mutex::new(Vec::new()),
            }
        }

        fn requests(&self) -> Vec<serde_json::Value> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl Caller for Script {
        fn call(
            &self,
            _plugin: &str,
            input: Vec<u8>,
            _timeout: Duration,
        ) -> Result<Vec<u8>, CallError> {
            self.requests
                .lock()
                .unwrap()
                .push(serde_json::from_slice(&input).expect("a JSON request"));
            self.answers
                .lock()
                .unwrap()
                .pop_front()
                .map(String::into_bytes)
                .ok_or(CallError::Crashed)
        }
    }

    type Answer = Box<dyn Fn(&Plan) -> Result<Fetched, FetchError> + Send + Sync>;
    /// A request as the server got it: the plan, its time limit and the token header, if any.
    type Seen = (Plan, Duration, Option<(String, String)>);

    /// A server that answers through `answer` and keeps what it was asked (with the token
    /// header, if one came).
    struct Server {
        answer: Answer,
        seen: Mutex<Vec<Seen>>,
    }

    impl Server {
        fn new(
            answer: impl Fn(&Plan) -> Result<Fetched, FetchError> + Send + Sync + 'static,
        ) -> Self {
            Self {
                answer: Box::new(answer),
                seen: Mutex::new(Vec::new()),
            }
        }

        fn paths(&self) -> Vec<String> {
            let seen = self.seen.lock().unwrap();
            seen.iter().map(|(plan, ..)| plan.path.clone()).collect()
        }
    }

    impl Fetcher for Server {
        fn fetch(
            &self,
            plan: &Plan,
            auth: Option<(&str, &str)>,
            limit: Duration,
        ) -> Result<Fetched, FetchError> {
            let auth = auth.map(|(name, value)| (name.to_owned(), value.to_owned()));
            self.seen.lock().unwrap().push((plan.clone(), limit, auth));
            (self.answer)(plan)
        }
    }

    fn ok(body: &str) -> Result<Fetched, FetchError> {
        Ok(Fetched {
            status: 200,
            content_type: b"application/json".to_vec(),
            location: Vec::new(),
            body: body.as_bytes().to_vec(),
        })
    }

    fn job(hosts: &[&str]) -> Job {
        Job {
            plugin: "alarm-feed".into(),
            api: 2,
            lang: Lang::En,
            origin: FetchFor::Refresh,
            command: None,
            request: api::request_json(&Call::Refresh, 2, Lang::En),
            timeout: Duration::from_secs(5),
            hosts: hosts
                .iter()
                .map(|id| net::parse_host_entry(id).unwrap())
                .collect(),
            budget: net::EXCHANGE_BUDGET,
            cancel: Arc::new(AtomicBool::new(false)),
            limiter: Arc::new(Mutex::new(RateLimit::network())),
            secrets: Vec::new(),
            settings: None,
            transfer: net::Transfer::V2,
        }
    }

    /// The job of a plugin whose token goes to alarms.example.com only.
    fn job_with_token() -> Job {
        Job {
            secrets: vec![(
                SecretRef::Main,
                Secret {
                    header: "Authorization".into(),
                    prefix: "Bearer ".into(),
                    hosts: vec![net::parse_host_entry("alarms.example.com").unwrap()],
                    key: "K".into(),
                    slot: "alarm-feed".into(),
                },
            )],
            ..job(&["alarms.example.com", "other.example"])
        }
    }

    fn fetch(urls: &[&str], state: Option<&str>) -> String {
        let requests: Vec<serde_json::Value> = urls
            .iter()
            .enumerate()
            .map(|(i, url)| serde_json::json!({"id": format!("r{i}"), "url": url}))
            .collect();
        serde_json::json!({"fetch": requests, "state": state}).to_string()
    }

    /// End to end through the real runtime: the answer of a sidebar with a table of 2,000 rows
    /// (some 400 KiB, more than API 1 and 2 may answer) reaches the sidebar whole.
    #[test]
    fn a_sidebar_of_2000_rows_comes_through_the_runtime() {
        let rows: Vec<serde_json::Value> = (0..2_000)
            .map(|n| {
                serde_json::json!({
                    "key": format!("r{n}"),
                    "cells": [format!("host-{n:05}.alarms.example.com"), {"text": "open", "color": "danger", "badge": true}, n],
                    "group": if n % 3 == 0 { "North" } else { "South" },
                    "detail": [{"label": "Id", "value": n}, {"label": "Note", "value": "door contact opened in hall 3"}],
                })
            })
            .collect();
        let answer = serde_json::json!({"panel": [{
            "type": "table", "id": "alarms", "search": true,
            "columns": [{"id": "name", "title": "Name"}, {"id": "state", "title": "State"}, {"id": "n", "title": "#"}],
            "rows": rows,
        }]})
        .to_string();
        assert!(answer.len() > api::MAX_OUTPUT, "{} bytes", answer.len());
        let runtime = crate::plugin_rt::Runtime::start().unwrap();
        runtime
            .load(
                "alarm-feed",
                crate::plugin::fixtures::answer_wasm(&answer),
                Duration::from_secs(5),
            )
            .unwrap();
        let call = Call::Panel {
            panel: "alarms".into(),
            event: crate::plugin::ui::Event::Open,
        };
        let job = Job {
            api: 3,
            origin: FetchFor::Panel,
            command: Some("alarms".into()),
            request: api::request_json(&call, 3, Lang::En),
            ..job(&[])
        };
        let bytes = execute(job, &runtime, None, None, None).result.unwrap();
        let tree = crate::plugin::ui::parse_answer(&bytes, 3)
            .unwrap()
            .tree
            .unwrap();
        assert_eq!(tree.table("alarms").unwrap().rows.len(), 2_000);
    }

    fn entries(log: &actlog::Shared) -> Vec<Entry> {
        log.lock().unwrap().entries().cloned().collect()
    }

    const DONE: &str = r#"{"actions":[{"status":{"text":"2 open alarms"}}]}"#;
    const BODY: &str = r#"{"open":2,"secret":"x-body"}"#;

    #[test]
    fn the_token_goes_only_to_its_servers_and_never_back_to_the_plugin() {
        use crate::plugin::secret::MemoryStore;
        let store = MemoryStore::default();
        store
            .set(
                "alarm-feed",
                "K",
                "Alarm feed: token",
                &Token::new("tok3n").unwrap(),
            )
            .unwrap();
        let first = r#"{"fetch":[
            {"id":"a","url":"https://alarms.example.com/x","secret":true},
            {"id":"b","url":"https://other.example/y"}]}"#;
        let second = r#"{"fetch":[
            {"id":"c","url":"https://other.example/z","secret":true},
            {"id":"d","url":"https://alarms.example.com/w","headers":{"Authorization":"Bearer mine"}}]}"#;
        let plugin = Script::new(&[first, second, DONE]);
        // Only a server that got the token can send it back.
        let server = Server::new(|plan| {
            ok(&if plan.secret.is_some() {
                format!("you sent tok3n to {}", plan.path)
            } else {
                "{}".to_owned()
            })
        });
        let log = actlog::ActionLog::open(None).shared();
        let ran = execute(
            job_with_token(),
            &plugin,
            Some(&server),
            Some(&store),
            Some(&log),
        );
        assert_eq!(ran.result, Ok(DONE.as_bytes().to_vec()));
        assert!(ran.notes.is_empty());
        let seen = server.seen.lock().unwrap().clone();
        let sent: Vec<(&str, Option<(&str, &str)>)> = seen
            .iter()
            .map(|(plan, _, auth)| {
                (
                    plan.path.as_str(),
                    auth.as_ref().map(|(n, v)| (n.as_str(), v.as_str())),
                )
            })
            .collect();
        assert_eq!(
            sent,
            [
                ("/x", Some(("Authorization", "Bearer tok3n"))),
                ("/y", None)
            ],
            "not to other servers, and a plugin cannot set the header itself"
        );
        let requests = plugin.requests();
        assert_eq!(
            requests[1]["responses"][0]["body"],
            format!("you sent {} to /x", net::SCRUBBED)
        );
        assert_eq!(requests[2]["responses"][0]["error"], "refused");
        assert_eq!(requests[2]["responses"][1]["error"], "refused");
        for request in &requests {
            assert!(!request.to_string().contains("tok3n"), "{request}");
        }
        let tokens: Vec<bool> = entries(&log)
            .iter()
            .map(|entry| entry.net.as_ref().unwrap().token)
            .collect();
        assert_eq!(tokens, [true, false, false, false]);
    }

    #[test]
    fn a_secret_field_goes_only_to_its_servers_and_every_token_is_scrubbed() {
        use crate::plugin::secret::MemoryStore;
        let store = MemoryStore::default();
        for (slot, token) in [
            ("alarm-feed", "main-tok"),
            ("alarm-feed/ticket", "tick-tok"),
        ] {
            store
                .set(slot, "K", "x", &Token::new(token).unwrap())
                .unwrap();
        }
        let mut job = job_with_token();
        job.secrets.push((
            SecretRef::Setting("ticket".into()),
            Secret {
                header: "X-Ticket".into(),
                prefix: String::new(),
                hosts: vec![net::parse_host_entry("other.example").unwrap()],
                key: "K".into(),
                slot: "alarm-feed/ticket".into(),
            },
        ));
        job.settings = Some(Arc::new(
            serde_json::json!({"path": "/x"})
                .as_object()
                .unwrap()
                .clone(),
        ));
        let first = r#"{"fetch":[
            {"id":"a","url":"https://other.example/t","secret":"ticket"},
            {"id":"b","url":"https://alarms.example.com/m","secret":true}]}"#;
        let second = r#"{"fetch":[
            {"id":"c","url":"https://alarms.example.com/t","secret":"ticket"},
            {"id":"d","url":"https://other.example/u","secret":"nope"}]}"#;
        let plugin = Script::new(&[first, second, DONE]);
        // The servers echo both tokens, whatever they got.
        let server = Server::new(|_| ok("main-tok and tick-tok"));
        let ran = execute(job, &plugin, Some(&server), Some(&store), None);
        assert_eq!(ran.result, Ok(DONE.as_bytes().to_vec()));
        let seen = server.seen.lock().unwrap().clone();
        let sent: Vec<(String, Option<(String, String)>)> = seen
            .into_iter()
            .map(|(plan, _, auth)| (plan.path, auth))
            .collect();
        assert_eq!(
            sent,
            [
                (
                    "/t".to_owned(),
                    Some(("X-Ticket".into(), "tick-tok".into()))
                ),
                (
                    "/m".to_owned(),
                    Some(("Authorization".into(), "Bearer main-tok".into()))
                ),
            ]
        );
        let requests = plugin.requests();
        let both = format!("{0} and {0}", net::SCRUBBED);
        assert_eq!(requests[1]["responses"][0]["body"], both);
        assert_eq!(requests[1]["responses"][1]["body"], both);
        assert_eq!(requests[2]["responses"][0]["error"], "refused");
        assert_eq!(requests[2]["responses"][1]["error"], "refused");
        // The fetched calls carry the settings too.
        assert_eq!(requests[1]["settings"]["path"], "/x");
        for request in &requests {
            let text = request.to_string();
            assert!(
                !text.contains("main-tok") && !text.contains("tick-tok"),
                "{text}"
            );
        }
    }

    #[test]
    fn a_missing_token_is_an_answer_and_one_note() {
        use crate::plugin::secret::MemoryStore;
        let ask = r#"{"fetch":[
            {"id":"a","url":"https://alarms.example.com/a","secret":true},
            {"id":"b","url":"https://alarms.example.com/b","secret":true}]}"#;
        let locked = MemoryStore::default();
        locked
            .set("alarm-feed", "K", "x", &Token::new("t").unwrap())
            .unwrap();
        locked.locked.store(true, Ordering::Relaxed);
        let other_key = MemoryStore::default();
        other_key
            .set("alarm-feed", "K-old", "x", &Token::new("t").unwrap())
            .unwrap();
        let missing = MemoryStore::missing();
        let cases: [(Option<&dyn SecretStore>, &str, Note); 4] = [
            (Some(&other_key), "secret-missing", Note::SecretMissing),
            (Some(&locked), "secret-locked", Note::SecretLocked),
            (Some(&missing), "secret-unavailable", Note::KeyringMissing),
            (None, "secret-unavailable", Note::KeyringMissing),
        ];
        for (store, error, note) in cases {
            let plugin = Script::new(&[ask, DONE]);
            let server = Server::new(|_| ok("{}"));
            let ran = execute(job_with_token(), &plugin, Some(&server), store, None);
            assert!(ran.result.is_ok(), "never the plugin's failure");
            assert_eq!(ran.notes, [note], "once for the exchange");
            assert!(server.paths().is_empty(), "nothing sent without the token");
            assert_eq!(
                plugin.requests()[1]["responses"],
                serde_json::json!([{"id": "a", "error": error}, {"id": "b", "error": error}])
            );
        }
    }

    #[test]
    fn two_rounds_of_requests_and_then_the_answer() {
        let first = fetch(
            &["https://alarms.example.com/api/alarms?state=open"],
            Some("s1"),
        );
        let second = fetch(
            &[
                "https://alarms.example.com/api/alarms/1",
                "https://alarms.example.com/api/alarms/2",
            ],
            None,
        );
        let plugin = Script::new(&[&first, &second, DONE]);
        let server = Server::new(|_| ok(BODY));
        let log = actlog::ActionLog::open(None).shared();
        let answer = run(
            job(&["alarms.example.com"]),
            &plugin,
            Some(&server),
            Some(&log),
        );
        assert_eq!(answer, Ok(DONE.as_bytes().to_vec()));
        assert_eq!(
            server.paths(),
            ["/api/alarms?state=open", "/api/alarms/1", "/api/alarms/2"]
        );
        let requests = plugin.requests();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0]["call"], "refresh");
        assert_eq!(requests[1]["call"], "fetched");
        assert_eq!(requests[1]["for"], "refresh");
        assert_eq!(requests[1]["state"], "s1");
        assert_eq!(
            requests[1]["responses"],
            serde_json::json!([{"id": "r0", "status": 200, "type": "application/json",
                "body": "{\"open\":2,\"secret\":\"x-body\"}"}])
        );
        assert!(requests[2].get("state").is_none());
        assert_eq!(requests[2]["responses"].as_array().unwrap().len(), 2);
        // One line per request: server, status and size, nothing of the path or the body.
        let entries = entries(&log);
        assert_eq!(entries.len(), 3);
        for entry in &entries {
            assert_eq!((entry.right, entry.outcome), (Right::Network, Outcome::Ok));
            let net = entry.net.as_ref().unwrap();
            assert_eq!(net.host.as_deref(), Some("alarms.example.com"));
            assert_eq!(net.status, Some(200));
            assert_eq!(net.bytes, u32::try_from(BODY.len()).unwrap());
            let line = actlog::format_line(entry);
            for content in ["/api", "state=open", "alarms/1", "open\":", "x-body"] {
                assert!(!line.contains(content), "{line}");
            }
        }
    }

    #[test]
    fn a_third_round_of_requests_is_a_plugin_failure() {
        let again = fetch(&["https://alarms.example.com/x"], None);
        let plugin = Script::new(&[&again, &again, &again, DONE]);
        let server = Server::new(|_| ok("{}"));
        let error = run(job(&["alarms.example.com"]), &plugin, Some(&server), None)
            .expect_err("a third round");
        assert!(matches!(error, CallError::BadOutput(_)));
        assert!(error.is_plugin_failure());
        assert_eq!(server.paths().len(), 2, "two rounds were made");
        assert_eq!(plugin.requests().len(), 3);
        // A malformed fetch answer is the plugin's failure too.
        let plugin = Script::new(&[r#"{"fetch":[]}"#]);
        let result = run(job(&["alarms.example.com"]), &plugin, Some(&server), None);
        assert!(result.is_err_and(|error| error.is_plugin_failure()));
    }

    #[test]
    fn the_policy_refuses_servers_the_user_approved() {
        use crate::policy::{self, Policy, Server as Allowed};
        policy::set_policy_for_test(Policy {
            servers: Some(vec![Allowed::Exact(
                net::parse_host_entry("other.example").unwrap(),
            )]),
            ..Policy::unrestricted()
        });
        let log = actlog::ActionLog::open(None).shared();
        let server = Server::new(|_| ok("{}"));
        let ask = fetch(&["https://alarms.example.com/x"], None);
        let plugin = Script::new(&[&ask, DONE]);
        let answer = run(
            job(&["alarms.example.com"]),
            &plugin,
            Some(&server),
            Some(&log),
        );
        assert_eq!(answer, Ok(DONE.as_bytes().to_vec()));
        assert_eq!(
            plugin.requests()[1]["responses"],
            serde_json::json!([{"id": "r0", "error": "refused"}])
        );
        assert!(server.paths().is_empty(), "nothing reaches the server");
        let entries = entries(&log);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].outcome, Outcome::Refused);
    }

    #[test]
    fn requests_outside_the_approved_servers_are_refused_answers() {
        let log = actlog::ActionLog::open(None).shared();
        let server = Server::new(|_| ok("{}"));
        // No server approved: every request is refused, none is made.
        let ask = fetch(&["https://alarms.example.com/x"], None);
        let plugin = Script::new(&[&ask, DONE]);
        let answer = run(job(&[]), &plugin, Some(&server), Some(&log));
        assert_eq!(answer, Ok(DONE.as_bytes().to_vec()));
        assert_eq!(
            plugin.requests()[1]["responses"],
            serde_json::json!([{"id": "r0", "error": "refused"}])
        );
        // Another server, and a bad request to an approved one.
        let ask = fetch(
            &[
                "https://evil.example/collect?d=screen",
                "http://alarms.example.com/x",
            ],
            None,
        );
        let plugin = Script::new(&[&ask, DONE]);
        let _ = run(
            job(&["alarms.example.com"]),
            &plugin,
            Some(&server),
            Some(&log),
        );
        assert!(server.paths().is_empty());
        let entries = entries(&log);
        assert_eq!(entries.len(), 3);
        for entry in &entries {
            assert_eq!(entry.outcome, Outcome::Refused);
            let net = entry.net.as_ref().unwrap();
            assert_eq!(
                (net.host.as_deref(), net.status, net.bytes),
                (None, None, 0)
            );
            assert!(!actlog::format_line(entry).contains("evil"));
        }
        let ask = r#"{"fetch":[{"id":"a","url":"https://alarms.example.com/x","headers":{"cookie":"a=b"}}]}"#;
        let plugin = Script::new(&[ask, DONE]);
        let _ = run(
            job(&["alarms.example.com"]),
            &plugin,
            Some(&server),
            Some(&log),
        );
        let last = log.lock().unwrap().entries().next_back().cloned().unwrap();
        assert_eq!(last.outcome, Outcome::Refused);
        assert_eq!(
            last.net.unwrap().host.as_deref(),
            Some("alarms.example.com"),
            "an approved server is named"
        );
        assert!(server.paths().is_empty());
    }

    #[test]
    fn an_api_1_plugin_is_called_once_as_before() {
        let ask = fetch(&["https://alarms.example.com/x"], None);
        let plugin = Script::new(&[&ask, DONE]);
        let server = Server::new(|_| ok("{}"));
        let mut old = job(&["alarms.example.com"]);
        old.api = 1;
        assert_eq!(run(old, &plugin, Some(&server), None), Ok(ask.into_bytes()));
        assert_eq!(plugin.requests().len(), 1);
        assert!(server.paths().is_empty());
    }

    #[test]
    fn a_cancelled_exchange_ends_without_blaming_the_plugin() {
        let ask = fetch(
            &[
                "https://alarms.example.com/a",
                "https://alarms.example.com/b",
            ],
            None,
        );
        let plugin = Script::new(&[&ask, DONE]);
        let job = job(&["alarms.example.com"]);
        let cancel = job.cancel.clone();
        // The plugin is turned off while its first request runs.
        let server = Server::new(move |_| {
            cancel.store(true, Ordering::Relaxed);
            ok("{}")
        });
        let result = run(job, &plugin, Some(&server), None);
        assert_eq!(result, Err(CallError::Cancelled));
        assert!(!CallError::Cancelled.is_plugin_failure());
        assert_eq!(server.paths(), ["/a"]);
        assert_eq!(
            plugin.requests().len(),
            1,
            "no fetched call after the cancel"
        );
    }

    /// Calls `script`, and is cancelled while it gives its answer number `at` (from 1).
    struct CancelledDuring {
        script: Script,
        cancel: Arc<AtomicBool>,
        at: usize,
    }

    impl Caller for CancelledDuring {
        fn call(
            &self,
            plugin: &str,
            input: Vec<u8>,
            timeout: Duration,
        ) -> Result<Vec<u8>, CallError> {
            let answer = self.script.call(plugin, input, timeout);
            if self.script.requests().len() == self.at {
                self.cancel.store(true, Ordering::Relaxed);
            }
            answer
        }
    }

    #[test]
    fn an_answer_given_while_the_exchange_is_cancelled_is_dropped() {
        let ask = fetch(&["https://alarms.example.com/a"], None);
        let server = Server::new(|_| ok(BODY));
        // Cancelled while the plugin works on the fetched data: its last answer is dropped.
        let first = job(&["alarms.example.com"]);
        let plugin = CancelledDuring {
            script: Script::new(&[&ask, DONE]),
            cancel: first.cancel.clone(),
            at: 2,
        };
        assert_eq!(
            run(first, &plugin, Some(&server), None),
            Err(CallError::Cancelled)
        );
        assert_eq!(plugin.script.requests().len(), 2);
        // Cancelled during the first call: no request is made.
        let second = job(&["alarms.example.com"]);
        let plugin = CancelledDuring {
            script: Script::new(&[&ask, DONE]),
            cancel: second.cancel.clone(),
            at: 1,
        };
        assert_eq!(
            run(second, &plugin, Some(&server), None),
            Err(CallError::Cancelled)
        );
        assert_eq!(server.paths(), ["/a"], "only the request of the first case");
    }

    #[test]
    fn the_rate_limit_counts_every_request_of_the_plugin() {
        let job = job(&["alarms.example.com"]);
        let start = Instant::now();
        {
            let mut limiter = job.limiter.lock().unwrap();
            for _ in 0..net::RATE_MAX - 1 {
                assert!(limiter.allow(start));
            }
        }
        let ask = fetch(
            &[
                "https://alarms.example.com/a",
                "https://alarms.example.com/b",
            ],
            None,
        );
        let plugin = Script::new(&[&ask, DONE]);
        let server = Server::new(|_| ok("{}"));
        let log = actlog::ActionLog::open(None).shared();
        let _ = run(job, &plugin, Some(&server), Some(&log));
        assert_eq!(server.paths(), ["/a"]);
        assert_eq!(
            plugin.requests()[1]["responses"][1],
            serde_json::json!({"id": "r1", "error": "rate-limited"})
        );
        let outcomes: Vec<Outcome> = entries(&log).iter().map(|entry| entry.outcome).collect();
        assert_eq!(outcomes, [Outcome::Ok, Outcome::RateLimited]);
    }

    #[test]
    fn api_3_requests_bring_their_timeouts_and_get_large_answers() {
        let ask = serde_json::json!({"fetch": [
            {"id": "long", "url": "https://alarms.example.com/a", "timeout": 120,
             "connect_timeout": 20},
            {"id": "odd", "url": "https://alarms.example.com/b", "timeout": 0}
        ]})
        .to_string();
        let big = "x".repeat(net::MAX_BODY * 4);
        let answer = big.clone();
        let server = Server::new(move |_| ok(&answer));
        let plugin = Script::new(&[&ask, DONE]);
        let mut v3 = job(&["alarms.example.com"]);
        v3.api = 3;
        v3.request = api::request_json(&Call::Refresh, 3, Lang::En);
        v3.transfer = net::Transfer::v3(net::DEFAULT_RESPONSE_MIB, None, None);
        v3.budget = net::exchange_budget(3);
        assert!(run(v3, &plugin, Some(&server), None).is_ok());
        {
            let seen = server.seen.lock().unwrap();
            assert_eq!(seen.len(), 1, "the one out of range is refused");
            let (plan, limit, _) = &seen[0];
            assert_eq!(plan.transfer.total, Duration::from_secs(120));
            assert_eq!(plan.transfer.connect, Duration::from_secs(20));
            assert_eq!(plan.transfer.max_body, 16 << 20);
            assert!(plan.transfer.gzip);
            assert!(*limit <= Duration::from_secs(120) && *limit > Duration::from_secs(100));
        }
        let responses = &plugin.requests()[1]["responses"];
        assert_eq!(responses[0]["body"], serde_json::json!(big));
        assert_eq!(responses[1]["error"], "refused");
        // API 2: the fields mean nothing, the limits stay.
        let plugin = Script::new(&[&ask, DONE]);
        assert!(run(job(&["alarms.example.com"]), &plugin, Some(&server), None).is_ok());
        let seen = server.seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        assert!(seen[1..]
            .iter()
            .all(|(plan, limit, _)| plan.transfer == net::Transfer::V2
                && *limit == net::REQUEST_TOTAL));
        let responses = &plugin.requests()[1]["responses"];
        assert_eq!(responses[0]["error"], "too-large");
        assert_eq!(responses[1]["error"], "too-large");
    }

    #[test]
    fn the_budget_bounds_every_request() {
        let ask = fetch(&["https://alarms.example.com/a"], None);
        let server = Server::new(|_| ok("{}"));
        let plugin = Script::new(&[&ask, DONE]);
        let mut spent = job(&["alarms.example.com"]);
        spent.budget = Duration::ZERO;
        let log = actlog::ActionLog::open(None).shared();
        assert!(run(spent, &plugin, Some(&server), Some(&log)).is_ok());
        assert!(server.paths().is_empty());
        assert_eq!(
            plugin.requests()[1]["responses"][0]["error"],
            serde_json::json!("timeout")
        );
        assert_eq!(entries(&log)[0].outcome, Outcome::Failed);
        // A request gets what is left of the budget, at most its own limit.
        let plugin = Script::new(&[&ask, DONE]);
        let mut short = job(&["alarms.example.com"]);
        short.budget = Duration::from_secs(5);
        assert!(run(short, &plugin, Some(&server), None).is_ok());
        let limit = server.seen.lock().unwrap()[0].1;
        assert!(limit <= Duration::from_secs(5) && limit > Duration::from_secs(3));
        let plugin = Script::new(&[&ask, DONE]);
        assert!(run(job(&["alarms.example.com"]), &plugin, Some(&server), None).is_ok());
        assert_eq!(server.seen.lock().unwrap()[1].1, net::REQUEST_TOTAL);
        // No HTTPS client: the request fails, the call does not.
        let plugin = Script::new(&[&ask, DONE]);
        assert!(run(job(&["alarms.example.com"]), &plugin, None, None).is_ok());
        assert_eq!(
            plugin.requests()[1]["responses"][0]["error"],
            serde_json::json!("failed")
        );
    }

    #[test]
    fn network_trouble_and_odd_responses_are_answers_for_the_plugin() {
        let first = fetch(
            &[
                "https://alarms.example.com/tls",
                "https://alarms.example.com/binary",
            ],
            None,
        );
        let second = fetch(
            &[
                "https://alarms.example.com/moved",
                "https://alarms.example.com/error",
            ],
            None,
        );
        let plugin = Script::new(&[&first, &second, DONE]);
        let server = Server::new(|plan| match plan.path.as_str() {
            "/tls" => Err(FetchError::Tls),
            "/binary" => Ok(Fetched {
                status: 200,
                body: vec![0xff, 0xfe, b'x'],
                ..Fetched::default()
            }),
            "/moved" => Ok(Fetched {
                status: 302,
                location: b"https://other.example/x\r\nSet-Cookie: a".to_vec(),
                ..Fetched::default()
            }),
            _ => Ok(Fetched {
                status: 500,
                content_type: b"text/plain".to_vec(),
                location: b"https://ignored.example/".to_vec(),
                body: b"oops".to_vec(),
            }),
        });
        let log = actlog::ActionLog::open(None).shared();
        let answer = run(
            job(&["alarms.example.com"]),
            &plugin,
            Some(&server),
            Some(&log),
        );
        assert_eq!(
            answer,
            Ok(DONE.as_bytes().to_vec()),
            "never the plugin's failure"
        );
        let requests = plugin.requests();
        assert_eq!(
            requests[1]["responses"],
            serde_json::json!([
                {"id": "r0", "error": "tls"},
                {"id": "r1", "error": "not-text"}
            ])
        );
        assert_eq!(
            requests[2]["responses"],
            serde_json::json!([
                {"id": "r0", "status": 302, "type": "",
                 "location": "https://other.example/xSet-Cookie: a", "body": ""},
                {"id": "r1", "status": 500, "type": "text/plain", "body": "oops"}
            ])
        );
        let outcomes: Vec<Outcome> = entries(&log).iter().map(|entry| entry.outcome).collect();
        assert_eq!(
            outcomes,
            [Outcome::Failed, Outcome::Ok, Outcome::Ok, Outcome::Ok],
            "a response arrived for all but the first"
        );
    }

    #[test]
    fn replies_are_text_and_never_hold_the_token() {
        let token = "tok3n-XYZ";
        let reply = reply(
            Fetched {
                status: 301,
                content_type: format!("text/plain; t={token}").into_bytes(),
                location: format!("https://a.example/{}{token}", "a".repeat(net::MAX_URL - 22))
                    .into_bytes(),
                body: format!("you sent {token}, {token}!").into_bytes(),
            },
            2,
            net::MAX_BODY,
            &[token.to_owned()],
        )
        .unwrap();
        assert_eq!(reply.body, format!("you sent {0}, {0}!", net::SCRUBBED));
        assert!(!reply.content_type.contains("tok"));
        let location = reply.location.unwrap();
        assert!(location.len() <= net::MAX_URL);
        assert!(
            !location.contains("tok"),
            "no part of the token is left by the cut"
        );
        // A body over the limit, and one that grows too much as JSON.
        let big = Fetched {
            status: 200,
            body: vec![b'x'; net::MAX_BODY + 1],
            ..Fetched::default()
        };
        assert_eq!(
            super::reply(big.clone(), 2, net::MAX_BODY, &[]),
            Err(FetchError::TooLarge)
        );
        let controls = Fetched {
            status: 200,
            body: vec![1; net::MAX_BODY],
            ..Fetched::default()
        };
        assert_eq!(
            super::reply(controls.clone(), 2, net::MAX_BODY, &[]),
            Err(FetchError::TooLarge)
        );
        // API 3: the limit of the transfer; the escaped size is the request's (`fitted`).
        assert!(super::reply(big, 3, net::MAX_BODY + 1, &[]).is_ok());
        assert!(super::reply(controls, 3, net::MAX_BODY, &[]).is_ok());
    }

    #[test]
    fn an_oversized_fetched_request_loses_its_largest_bodies() {
        let response = |id: &str, size: usize| Response {
            id: id.into(),
            result: Ok(Reply {
                status: 200,
                content_type: String::new(),
                location: None,
                body: "b".repeat(size),
            }),
        };
        let call = Call::Fetched {
            origin: FetchFor::Status,
            command: None,
            state: Some("s".into()),
            responses: vec![
                response("small", 100),
                response("large", 1000),
                Response {
                    id: "failed".into(),
                    result: Err(FetchError::Connect),
                },
            ],
        };
        let full = api::request_json(&call, 2, Lang::En).len();
        let fitted_json = |limit| -> serde_json::Value {
            serde_json::from_slice(&fitted(call.clone(), 2, Lang::En, None, limit)).unwrap()
        };
        assert_eq!(fitted_json(full)["responses"][1]["status"], 200, "it fits");
        let json = fitted_json(full - 1);
        assert_eq!(json["responses"][1]["error"], "too-large");
        assert_eq!(json["responses"][0]["status"], 200);
        assert_eq!(json["responses"][2]["error"], "connect");
        // Dropping the large one is not enough.
        let json = fitted_json(full - 1100);
        assert_eq!(json["responses"][0]["error"], "too-large");
        assert_eq!(json["state"], "s");
        // Nothing left to drop: given as it is (the runtime refuses it).
        assert!(fitted(call, 2, Lang::En, None, 10).len() > 10);
    }
}
