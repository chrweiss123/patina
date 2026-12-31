// SPDX-License-Identifier: GPL-3.0-or-later
//! What the app provides to one plugin (`HostApi`). The methods run on the plugin worker thread
//! and are called only after the rights gate said yes (`rights_gate.rs`); they never check
//! rights again but they check what the gate cannot: that a network target is approved, that a
//! secret exists, that the arguments are well formed.
//!
//! What needs the UI thread (panes, commands, toasts, the clipboard, the event bus) is sent as a
//! [`Request`] and waited for with a time limit: the UI answers on its next tick. Nothing here
//! waits for the UI longer than [`WAIT`], and the UI never waits for a plugin.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use patina_ids::PluginId;
use patina_plugin_host::api::HostApi;
use patina_plugin_host::wit::patina::plugin::net::{
    Method as WitMethod, Request as NetRequest, Response,
};
use patina_plugin_host::wit::patina::plugin::types::{
    Contributions, Error, ErrorCode, Level, Value,
};
use patina_plugin_host::Permit;

use crate::plugin::manifest::{Manifest, SettingKind, SettingValue};
use crate::plugin::net::{self, FetchError, Fetcher, HostEntry, Method, Plan, Transfer};
use crate::plugin::secret::{self, SecretStore, TokenState};
use crate::plugin::store::{Store, StoreError};
use crate::plugin::values::Values;
use crate::ratelimit::RateLimit;

/// How long a call into the UI is waited for.
pub const WAIT: Duration = Duration::from_secs(3);
/// The lines of a plugin's log kept for its page.
pub const LOG_LINES: usize = 200;
/// At most this many requests to the network a minute for a plugin.
pub const FETCHES_PER_MINUTE: usize = 60;
/// What a plugin may show the user (a toast, a clipboard copy) in ten seconds: the queue to the
/// UI thread has no other bound, and a script can make millions of calls in one turn.
pub const NOTICES_PER_10S: usize = 10;
/// Requests without an answer to the UI thread (events, refreshes, subscriptions, settings
/// saved to disk) in ten seconds, all kinds together. Each kind has a budget of its own below,
/// so a plugin that publishes the numbers of several counters at 10 Hz does not use up what a
/// refresh or a setting needs.
pub const REQUESTS_PER_10S: usize = 700;
/// Published events in ten seconds: up to six counters at 10 Hz.
pub const PUBLISHES_PER_10S: usize = 600;
/// Asks to draw a view again in ten seconds.
pub const REFRESHES_PER_10S: usize = 200;
/// Commands a plugin starts with `commands.run` in ten seconds (a standing "this session" answer
/// must not let it open tabs without end, or two plugins run each other's commands in a loop).
pub const RUNS_PER_10S: usize = 20;
/// Subscriptions (each replaces the last one) in ten seconds.
pub const SUBSCRIBES_PER_10S: usize = 20;
/// Settings written to disk in ten seconds.
pub const SETTING_SAVES_PER_10S: usize = 60;
/// How many requests of one plugin may wait for the UI thread at once (the UI takes 256 of all
/// plugins' requests every 100 ms): a plugin in a loop for the whole time of a call must not fill
/// the memory, and one that does gets errors, the others are not slowed down.
pub const MAX_WAITING: usize = 1024;
/// What one request may take (the call's own limit is a little more).
const FETCH_CONNECT: Duration = Duration::from_secs(2);
const FETCH_TOTAL: Duration = Duration::from_secs(4);

const TEN_SECONDS: Duration = Duration::from_secs(10);

/// File dialogs a plugin may open in a minute (API 7.1), and how long a file the user opened
/// waits for `files.take`.
pub const FILE_DIALOGS_PER_MINUTE: usize = 4;
pub const FILE_KEPT: Duration = Duration::from_secs(60);

pub fn error(code: ErrorCode, message: impl Into<String>) -> Error {
    Error {
        code,
        message: message.into(),
    }
}

/// What a plugin does with a pane (the UI thread answers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneOp {
    Read { pane: u64, lines: u32 },
    Selection { pane: u64 },
    Cwd { pane: u64 },
    Host { pane: u64 },
    Send { pane: u64, text: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum PaneAnswer {
    Text(String),
    Maybe(Option<String>),
    Host(Option<patina_plugin_host::wit::patina::plugin::types::PaneHost>),
    Done,
}

/// What a plugin asks of a file dialog (API 7.1).
#[derive(Debug)]
pub enum FileAsk {
    Open {
        id: String,
        title: String,
        extensions: Vec<String>,
    },
    Save {
        id: String,
        title: String,
        suggested: String,
        data: Vec<u8>,
    },
}

pub type Reply<T> = SyncSender<Result<T, Error>>;

/// A request with the run of the plugin that made it (see `Plugins::prepare_load`): a request
/// still queued when its plugin was stopped, or stopped and started again, is dropped by the UI
/// thread and never executed.
#[derive(Debug)]
pub struct Queued {
    pub instance: u64,
    pub request: Request,
}

/// A request of a plugin to the UI thread.
#[derive(Debug)]
pub enum Request {
    Pane {
        plugin: PluginId,
        op: PaneOp,
        reply: Reply<PaneAnswer>,
    },
    Run {
        plugin: PluginId,
        id: String,
        args: Vec<(String, String)>,
        reply: Reply<()>,
    },
    /// A setting the plugin changed itself: contributions it switches may have to change.
    SettingChanged {
        plugin: PluginId,
    },
    /// The plugin opens its own sidebar view (API 7.1).
    OpenView {
        plugin: PluginId,
        id: String,
        reply: Reply<()>,
    },
    /// The plugin asks for a file dialog (API 7.1); the answer says whether it opened.
    File {
        plugin: PluginId,
        ask: FileAsk,
        reply: Reply<()>,
    },
    Toast {
        plugin: PluginId,
        level: Level,
        text: String,
    },
    Clipboard {
        plugin: PluginId,
        text: String,
    },
    Publish {
        plugin: PluginId,
        name: String,
        data: String,
    },
    Subscribe {
        plugin: PluginId,
        kinds: Vec<String>,
    },
    Refresh {
        plugin: PluginId,
        id: String,
    },
}

impl Request {
    /// The plugin that asked.
    pub fn plugin(&self) -> &PluginId {
        match self {
            Request::Pane { plugin, .. }
            | Request::Run { plugin, .. }
            | Request::OpenView { plugin, .. }
            | Request::File { plugin, .. }
            | Request::SettingChanged { plugin }
            | Request::Toast { plugin, .. }
            | Request::Clipboard { plugin, .. }
            | Request::Publish { plugin, .. }
            | Request::Subscribe { plugin, .. }
            | Request::Refresh { plugin, .. } => plugin,
        }
    }
}

/// The requests that wait for the UI thread, counted per plugin ([`MAX_WAITING`]).
#[derive(Clone, Default)]
pub struct Waiting(Arc<Mutex<BTreeMap<String, usize>>>);

impl Waiting {
    /// Counts a request of `plugin`; false when it has too many waiting.
    fn enter(&self, plugin: &str) -> bool {
        let mut map = lock(&self.0);
        let n = map.entry(plugin.to_owned()).or_default();
        if *n >= MAX_WAITING {
            return false;
        }
        *n += 1;
        true
    }

    /// A new run of `plugin` starts: what the old run left in the queue does not count against
    /// it (the UI thread still takes those requests, `left` never goes below zero).
    pub fn reset(&self, plugin: &str) {
        lock(&self.0).remove(plugin);
    }

    /// The UI thread took a request of `plugin`.
    pub fn left(&self, plugin: &str) {
        let mut map = lock(&self.0);
        if let Some(n) = map.get_mut(plugin) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(plugin);
            }
        }
    }
}

/// A timer a plugin started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer {
    pub every: Duration,
    pub repeat: bool,
    pub next: Instant,
}

/// What `init` registered, both as the plugin wrote it and as the dock points take it.
#[derive(Clone, Debug)]
pub struct Declared {
    pub docks: patina_docks::Contributions,
    /// The counters of the bar items with the number they start at, by their channel.
    pub counters: Vec<(String, crate::plugin::counter::Reading)>,
}

/// The one thing that is shared between the UI thread and the worker.
pub struct PluginApi {
    id: PluginId,
    manifest: Arc<Manifest>,
    /// The signing key (fingerprint) the plugin's secrets are bound to, or `unsigned`.
    key: String,
    store: Arc<Store>,
    values: Mutex<Values>,
    data_dir: Option<PathBuf>,
    secrets: Arc<dyn SecretStore>,
    net: Arc<dyn Fetcher>,
    targets: BTreeMap<String, HostEntry>,
    /// The run of the plugin this is the API of (`Plugins::prepare_load` counts them).
    instance: u64,
    /// The plugin was stopped: nothing it calls reaches the UI thread any more.
    stopped: AtomicBool,
    ui: mpsc::Sender<Queued>,
    waiting: Waiting,
    timers: Mutex<BTreeMap<String, Timer>>,
    logs: Mutex<VecDeque<String>>,
    declared: Mutex<Option<Declared>>,
    fetches: Mutex<RateLimit>,
    notices: Mutex<RateLimit>,
    /// File dialogs asked for, and the file the user opened that waits for `files.take`.
    dialogs: Mutex<RateLimit>,
    taken: Mutex<Option<(String, Vec<u8>, Instant)>>,
    /// The budgets by kind of request; `requests` is the cap of all of them together.
    publishes: Mutex<RateLimit>,
    refreshes: Mutex<RateLimit>,
    subscribes: Mutex<RateLimit>,
    runs: Mutex<RateLimit>,
    saves: Mutex<RateLimit>,
    requests: Mutex<RateLimit>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What it takes to make the API of a plugin.
pub struct Parts {
    pub manifest: Arc<Manifest>,
    pub key: Option<String>,
    pub store: Arc<Store>,
    pub values: Values,
    pub data_dir: Option<PathBuf>,
    pub secrets: Arc<dyn SecretStore>,
    pub net: Arc<dyn Fetcher>,
    /// The approved network targets of the consent (`name=host[:port]`).
    pub approved: Vec<String>,
    pub ui: mpsc::Sender<Queued>,
    pub waiting: Waiting,
    pub instance: u64,
}

impl PluginApi {
    pub fn new(parts: Parts) -> Arc<PluginApi> {
        let targets = parts
            .manifest
            .net
            .iter()
            .filter(|t| parts.approved.contains(&t.id()))
            .map(|t| (t.name.clone(), t.host.clone()))
            .collect();
        Arc::new(PluginApi {
            id: PluginId(parts.manifest.id.clone()),
            key: secret::key_attr(parts.key.as_deref()),
            manifest: parts.manifest,
            store: parts.store,
            values: Mutex::new(parts.values),
            data_dir: parts.data_dir,
            secrets: parts.secrets,
            net: parts.net,
            targets,
            instance: parts.instance,
            stopped: AtomicBool::new(false),
            ui: parts.ui,
            waiting: parts.waiting,
            timers: Mutex::new(BTreeMap::new()),
            logs: Mutex::new(VecDeque::new()),
            declared: Mutex::new(None),
            fetches: Mutex::new(RateLimit::new(FETCHES_PER_MINUTE, Duration::from_secs(60))),
            notices: Mutex::new(RateLimit::new(NOTICES_PER_10S, Duration::from_secs(10))),
            dialogs: Mutex::new(RateLimit::new(
                FILE_DIALOGS_PER_MINUTE,
                Duration::from_secs(60),
            )),
            taken: Mutex::new(None),
            publishes: Mutex::new(RateLimit::new(PUBLISHES_PER_10S, TEN_SECONDS)),
            refreshes: Mutex::new(RateLimit::new(REFRESHES_PER_10S, TEN_SECONDS)),
            subscribes: Mutex::new(RateLimit::new(SUBSCRIBES_PER_10S, TEN_SECONDS)),
            runs: Mutex::new(RateLimit::new(RUNS_PER_10S, TEN_SECONDS)),
            saves: Mutex::new(RateLimit::new(SETTING_SAVES_PER_10S, TEN_SECONDS)),
            requests: Mutex::new(RateLimit::new(REQUESTS_PER_10S, TEN_SECONDS)),
        })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// What `init` registered (once it has).
    pub fn declared(&self) -> Option<Declared> {
        lock(&self.declared).clone()
    }

    /// The timers that are due at `now`; a one-shot timer is gone, a repeating one is set to the
    /// next moment after `now` (a plugin never gets a burst of the ticks it missed).
    pub fn timers_due(&self, now: Instant) -> Vec<(String, bool)> {
        let mut due = Vec::new();
        let mut timers = lock(&self.timers);
        for (id, t) in timers.iter_mut() {
            if t.next <= now {
                due.push((id.clone(), t.repeat));
                t.next = now + t.every;
            }
        }
        timers.retain(|id, t| t.repeat || !due.iter().any(|(d, _)| d == id));
        due
    }

    /// The plugin is stopped: its timers end and what it still calls reaches nobody. A call
    /// into the UI thread fails; a setting is not saved.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        lock(&self.timers).clear();
        lock(&self.taken).take();
    }

    /// The user opened a file for the request `id`: it waits for `files.take` (one file, for
    /// [`FILE_KEPT`]; a newer one replaces it).
    pub fn offer_file(&self, id: &str, data: Vec<u8>) {
        *lock(&self.taken) = Some((id.to_owned(), data, Instant::now()));
    }

    /// The server a `net.fetch` target names, and whether only public addresses may be used for
    /// it: a target of the manifest (approved at install), or the address the user typed in a
    /// `net_target` setting, as far as it still fits that setting's schema.
    fn target(&self, name: &str) -> Option<(HostEntry, bool)> {
        if let Some(host) = self.targets.get(name) {
            return Some((host.clone(), false));
        }
        let schema = self.net_schema(name)?;
        let Some(SettingValue::Text(text)) = self.setting(name) else {
            return None;
        };
        let host = net::parse_target(&text, schema).ok()?;
        Some((host, !schema.private))
    }

    fn net_schema(&self, key: &str) -> Option<&net::NetSchema> {
        self.manifest
            .settings
            .iter()
            .flat_map(|s| s.items.iter())
            .find_map(|i| match &i.kind {
                SettingKind::NetTarget(schema) if i.key == key => Some(schema),
                _ => None,
            })
    }

    /// The `net_target` settings that hold an address now, as `name` → `host:port`: what the
    /// rights gate and the policy see of them (see `Plugins::consented`).
    pub fn net_targets(&self) -> BTreeMap<String, String> {
        self.manifest
            .settings
            .iter()
            .flat_map(|s| s.items.iter())
            .filter(|i| matches!(i.kind, SettingKind::NetTarget(_)))
            .filter_map(|i| Some((i.key.clone(), self.target(&i.key)?.0.resource())))
            .collect()
    }

    pub fn setting(&self, key: &str) -> Option<SettingValue> {
        lock(&self.values).get(key)
    }

    /// The user changed a setting on the plugin's page.
    pub fn set_setting(&self, key: &str, value: SettingValue) -> Result<bool, String> {
        let mut values = lock(&self.values);
        let changed = values.set(key, value)?;
        if changed {
            if let Some(dir) = &self.data_dir {
                values.save(dir).map_err(|e| e.to_string())?;
            }
        }
        Ok(changed)
    }

    fn secret_slot(&self, name: &str) -> Option<String> {
        self.manifest
            .settings
            .iter()
            .flat_map(|s| s.items.iter())
            .find(|i| i.key == name && matches!(i.kind, SettingKind::Text { secret: true, .. }))
            .map(|i| secret::slot(&self.id.0, Some(&i.key)))
    }

    /// A file dialog: counted against the budget of four a minute, then the UI thread opens it
    /// (or says why not).
    fn ask_file(&self, ask: FileAsk) -> Result<(), Error> {
        if !lock(&self.dialogs).allow(Instant::now()) {
            return Err(error(
                ErrorCode::Unavailable,
                "too many file dialogs; try again in a moment",
            ));
        }
        self.ask_ui(|reply| Request::File {
            plugin: self.id.clone(),
            ask,
            reply,
        })
    }

    fn ask_ui<T>(&self, make: impl FnOnce(Reply<T>) -> Request) -> Result<T, Error> {
        let (reply, rx): (Reply<T>, Receiver<Result<T, Error>>) = mpsc::sync_channel(1);
        self.tell_ui(make(reply))?;
        rx.recv_timeout(WAIT).map_err(|_| {
            error(
                ErrorCode::Unavailable,
                "the application did not answer in time",
            )
        })?
    }

    /// Sends a request that waits for no answer, within the budget of its kind (`limit`) and the
    /// cap of all kinds together (see [`REQUESTS_PER_10S`]).
    fn tell_ui_within(&self, limit: &Mutex<RateLimit>, request: Request) -> Result<(), Error> {
        self.within(limit)?;
        self.tell_ui(request)
    }

    /// Counts one request against `limit` and the overall cap.
    fn within(&self, limit: &Mutex<RateLimit>) -> Result<(), Error> {
        let now = Instant::now();
        // The overall cap is asked only for a request the budget of its kind let through.
        if lock(limit).allow(now) && lock(&self.requests).allow(now) {
            return Ok(());
        }
        Err(error(
            ErrorCode::Unavailable,
            "too many requests; try again in a moment",
        ))
    }

    fn tell_ui(&self, request: Request) -> Result<(), Error> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err(error(ErrorCode::Unavailable, "the plugin is stopped"));
        }
        if !self.waiting.enter(&self.id.0) {
            return Err(error(
                ErrorCode::Unavailable,
                "too many requests wait for the application; try again in a moment",
            ));
        }
        let queued = Queued {
            instance: self.instance,
            request,
        };
        self.ui.send(queued).map_err(|_| {
            self.waiting.left(&self.id.0);
            error(ErrorCode::Unavailable, "the application is closing")
        })
    }
}

fn store_error(e: StoreError) -> Error {
    match e {
        StoreError::BadKey => error(ErrorCode::Invalid, "the key is not valid"),
        StoreError::Full => error(ErrorCode::TooLarge, "the store of the plugin is full"),
        StoreError::Unavailable => error(ErrorCode::Unavailable, "the store cannot be used"),
    }
}

fn fetch_error(e: FetchError) -> Error {
    let code = match e {
        FetchError::Refused => ErrorCode::Denied,
        FetchError::TooLarge => ErrorCode::TooLarge,
        _ => ErrorCode::Unavailable,
    };
    error(code, format!("the request failed: {}", e.id()))
}

pub(super) fn value_in(v: SettingValue) -> Value {
    match v {
        SettingValue::Flag(b) => Value::Flag(b),
        SettingValue::Integer(n) => Value::Integer(n),
        SettingValue::Number(n) => Value::Number(n),
        SettingValue::Text(t) => Value::Text(t),
    }
}

fn value_out(v: Value) -> SettingValue {
    match v {
        Value::Flag(b) => SettingValue::Flag(b),
        Value::Integer(n) => SettingValue::Integer(n),
        Value::Number(n) => SettingValue::Number(n),
        Value::Text(t) => SettingValue::Text(t),
    }
}

/// `body` with every occurrence of `token` replaced by the scrub mark.
fn scrubbed(body: Vec<u8>, token: &str) -> Vec<u8> {
    let needle = token.as_bytes();
    if needle.is_empty() || body.len() < needle.len() {
        return body;
    }
    let mark = net::SCRUBBED.as_bytes();
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        if body[i..].starts_with(needle) {
            out.extend_from_slice(mark);
            i += needle.len();
        } else {
            out.push(body[i]);
            i += 1;
        }
    }
    out
}

impl PluginApi {
    /// The request as a checked plan: the approved server, a path of plain characters, the few
    /// headers a plugin may set.
    fn plan(&self, request: &NetRequest) -> Result<Plan, Error> {
        let (host, public_only) = self
            .target(&request.target)
            .ok_or_else(|| error(ErrorCode::Denied, "this network target was not approved"))?;
        let path = request.path.as_str();
        if path.len() > net::MAX_URL
            || !path.starts_with('/')
            || !path.bytes().all(net::url_char)
            || path.contains('#')
        {
            return Err(error(ErrorCode::Invalid, "the path is not valid"));
        }
        let method = match request.method {
            WitMethod::Get => Method::Get,
            WitMethod::Post => Method::Post,
            WitMethod::Put => Method::Put,
            WitMethod::Delete => Method::Delete,
        };
        let body = match (method, &request.body) {
            (Method::Get | Method::Delete, Some(b)) if !b.is_empty() => {
                return Err(error(ErrorCode::Invalid, "this method has no body"))
            }
            (Method::Get | Method::Delete, _) => None,
            (_, body) => Some(body.clone().unwrap_or_default()),
        };
        let secret_names: Vec<String> = request
            .secret_headers
            .iter()
            .map(|s| s.header.to_ascii_lowercase())
            .collect();
        let mut headers: Vec<(String, String)> = Vec::new();
        for (name, value) in &request.headers {
            let name = name.to_ascii_lowercase();
            if !net::header_name_ok(&name)
                || !net::header_allowed(&name)
                || secret_names.contains(&name)
                || !net::header_value_ok(value)
                || headers.iter().any(|(known, _)| *known == name)
            {
                return Err(error(
                    ErrorCode::Invalid,
                    format!("the header {name} is not allowed"),
                ));
            }
            headers.push((name, value.clone()));
        }
        Ok(Plan {
            id: request.target.clone(),
            method,
            host,
            public_only,
            path: path.to_owned(),
            headers,
            body,
            transfer: Transfer {
                max_body: patina_plugin_host::limits::MAX_RESPONSE_BODY,
                gzip: true,
                connect: FETCH_CONNECT,
                total: FETCH_TOTAL,
            },
        })
    }
}

impl HostApi for PluginApi {
    fn log(&self, _: &Permit, level: Level, message: &str) {
        let tag = match level {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        };
        let mut logs = lock(&self.logs);
        if logs.len() >= LOG_LINES {
            logs.pop_front();
        }
        logs.push_back(format!("{tag}: {}", crate::cleantext::one_line(message)));
    }

    fn fetch(&self, _: &Permit, request: NetRequest) -> Result<Response, Error> {
        let plan = self.plan(&request)?;
        if !lock(&self.fetches).allow(Instant::now()) {
            return Err(error(
                ErrorCode::Unavailable,
                "too many requests; try again in a moment",
            ));
        }
        // The values of the secrets the request names, bound to this plugin's key.
        let mut auth: Vec<(String, String)> = Vec::new();
        let mut tokens: Vec<String> = Vec::new();
        for s in &request.secret_headers {
            let header = s.header.to_ascii_lowercase();
            if !net::header_name_ok(&header)
                || !net::header_text_ok(&s.prefix)
                || auth.iter().any(|(h, _)| *h == header)
                || plan.headers.iter().any(|(h, _)| *h == header)
            {
                return Err(error(ErrorCode::Invalid, "a secret header is not valid"));
            }
            let slot = self
                .secret_slot(&s.secret)
                .ok_or_else(|| error(ErrorCode::NotFound, "no such secret"))?;
            let token = match self.secrets.get(&slot, &self.key) {
                Ok(Some(token)) => token,
                Ok(None) => return Err(error(ErrorCode::NotFound, "the secret is not set")),
                Err(e) => return Err(error(ErrorCode::Unavailable, e.message())),
            };
            auth.push((header, format!("{}{}", s.prefix, token.expose())));
            tokens.push(token.expose().to_owned());
        }
        let refs: Vec<(&str, &str)> = auth.iter().map(|(h, v)| (h.as_str(), v.as_str())).collect();
        let fetched = self
            .net
            .fetch(&plan, &refs, FETCH_TOTAL)
            .map_err(fetch_error)?;
        let mut body = fetched.body;
        for token in &tokens {
            body = scrubbed(body, token);
        }
        let mut headers = Vec::new();
        if !fetched.content_type.is_empty() {
            headers.push((
                "content-type".to_owned(),
                net::header_text(&fetched.content_type, 256),
            ));
        }
        if !fetched.location.is_empty() {
            let mut location = net::header_text(&fetched.location, 2048);
            for token in &tokens {
                location = net::scrub(&location, token);
            }
            headers.push(("location".to_owned(), location));
        }
        Ok(Response {
            status: fetched.status,
            headers,
            body,
        })
    }

    fn store_get(&self, _: &Permit, key: &str) -> Result<Option<Vec<u8>>, Error> {
        self.store.get(key).map_err(store_error)
    }

    fn store_set(&self, _: &Permit, key: &str, value: &[u8]) -> Result<(), Error> {
        self.store.set(key, value).map_err(store_error)
    }

    fn store_delete(&self, _: &Permit, key: &str) -> Result<bool, Error> {
        self.store.delete(key).map_err(store_error)
    }

    fn store_keys(&self, _: &Permit, prefix: &str) -> Result<Vec<String>, Error> {
        self.store.keys(prefix).map_err(store_error)
    }

    fn store_clear(&self, _: &Permit) -> Result<(), Error> {
        self.store.clear().map_err(store_error)
    }

    fn secret_has(&self, _: &Permit, name: &str) -> Result<bool, Error> {
        let Some(slot) = self.secret_slot(name) else {
            return Ok(false);
        };
        match self.secrets.state(&slot, &self.key) {
            Ok(state) => Ok(state == TokenState::Set),
            Err(e) => Err(error(ErrorCode::Unavailable, e.message())),
        }
    }

    fn secret_names(&self, _: &Permit) -> Result<Vec<String>, Error> {
        Ok(self
            .manifest
            .settings
            .iter()
            .flat_map(|s| s.items.iter())
            .filter(|i| matches!(i.kind, SettingKind::Text { secret: true, .. }))
            .map(|i| i.key.clone())
            .collect())
    }

    fn pane_read_text(&self, _: &Permit, pane: u64, lines: u32) -> Result<String, Error> {
        match self.ask_ui(|reply| Request::Pane {
            plugin: self.id.clone(),
            op: PaneOp::Read { pane, lines },
            reply,
        })? {
            PaneAnswer::Text(t) => Ok(t),
            _ => Err(error(ErrorCode::Failed, "unexpected answer")),
        }
    }

    fn pane_selection(&self, _: &Permit, pane: u64) -> Result<Option<String>, Error> {
        match self.ask_ui(|reply| Request::Pane {
            plugin: self.id.clone(),
            op: PaneOp::Selection { pane },
            reply,
        })? {
            PaneAnswer::Maybe(t) => Ok(t),
            _ => Err(error(ErrorCode::Failed, "unexpected answer")),
        }
    }

    fn pane_cwd(&self, _: &Permit, pane: u64) -> Result<Option<String>, Error> {
        match self.ask_ui(|reply| Request::Pane {
            plugin: self.id.clone(),
            op: PaneOp::Cwd { pane },
            reply,
        })? {
            PaneAnswer::Maybe(t) => Ok(t),
            _ => Err(error(ErrorCode::Failed, "unexpected answer")),
        }
    }

    fn pane_host(
        &self,
        _: &Permit,
        pane: u64,
    ) -> Result<Option<patina_plugin_host::wit::patina::plugin::types::PaneHost>, Error> {
        match self.ask_ui(|reply| Request::Pane {
            plugin: self.id.clone(),
            op: PaneOp::Host { pane },
            reply,
        })? {
            PaneAnswer::Host(host) => Ok(host),
            _ => Err(error(ErrorCode::Failed, "unexpected answer")),
        }
    }

    fn pane_send_text(&self, _: &Permit, pane: u64, text: &str) -> Result<(), Error> {
        self.ask_ui(|reply| Request::Pane {
            plugin: self.id.clone(),
            op: PaneOp::Send {
                pane,
                text: text.to_owned(),
            },
            reply,
        })
        .map(|_| ())
    }

    fn run_command(&self, _: &Permit, id: &str, args: &[(String, String)]) -> Result<(), Error> {
        self.within(&self.runs)?;
        self.ask_ui(|reply| Request::Run {
            plugin: self.id.clone(),
            id: id.to_owned(),
            args: args.to_vec(),
            reply,
        })
    }

    fn clock(&self) -> patina_plugin_host::wit::patina::plugin::env::Clock {
        let unix = crate::clock::now_millis() / 1000;
        patina_plugin_host::wit::patina::plugin::env::Clock {
            unix: i64::try_from(unix).unwrap_or(i64::MAX),
            utc_offset: crate::clock::local_offset(unix),
            zone: crate::clock::zone_name(),
        }
    }

    fn language(&self) -> String {
        match crate::i18n::language() {
            crate::i18n::Lang::De => "de",
            crate::i18n::Lang::En => "en",
        }
        .to_owned()
    }

    fn open_view(&self, _: &Permit, id: &str) -> Result<(), Error> {
        self.ask_ui(|reply| Request::OpenView {
            plugin: self.id.clone(),
            id: id.to_owned(),
            reply,
        })
    }

    fn files_open(
        &self,
        _: &Permit,
        id: &str,
        title: &str,
        extensions: &[String],
    ) -> Result<(), Error> {
        self.ask_file(FileAsk::Open {
            id: id.to_owned(),
            title: title.to_owned(),
            extensions: extensions.to_vec(),
        })
    }

    fn files_save(
        &self,
        _: &Permit,
        id: &str,
        title: &str,
        suggested: &str,
        data: &[u8],
    ) -> Result<(), Error> {
        self.ask_file(FileAsk::Save {
            id: id.to_owned(),
            title: title.to_owned(),
            suggested: suggested.to_owned(),
            data: data.to_vec(),
        })
    }

    fn files_take(&self, _: &Permit, id: &str) -> Result<Option<Vec<u8>>, Error> {
        let mut taken = lock(&self.taken);
        match taken.take() {
            Some((kept, data, at)) if kept == id && at.elapsed() <= FILE_KEPT => Ok(Some(data)),
            // The file of another request stays for its own `take`.
            Some((kept, data, at)) if kept != id && at.elapsed() <= FILE_KEPT => {
                *taken = Some((kept, data, at));
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn events_subscribe(&self, _: &[Permit], kinds: &[String]) -> Result<(), Error> {
        for kind in kinds {
            if kind != patina_plugin_host::limits::LOCALE_EVENT
                && patina_events::EventKind::parse(kind).is_none()
            {
                return Err(error(
                    ErrorCode::Invalid,
                    format!("{kind} is not a kind of event"),
                ));
            }
        }
        self.tell_ui_within(
            &self.subscribes,
            Request::Subscribe {
                plugin: self.id.clone(),
                kinds: kinds.to_vec(),
            },
        )
    }

    fn events_publish(&self, _: &Permit, name: &str, data: &str) -> Result<(), Error> {
        // Checked now, so the plugin learns of a bad name or too much data.
        patina_events::Event::custom(&format!("plugin.{}.{name}", self.id.0), data)
            .map_err(|e| error(ErrorCode::Invalid, e.to_string()))?;
        self.tell_ui_within(
            &self.publishes,
            Request::Publish {
                plugin: self.id.clone(),
                name: name.to_owned(),
                data: data.to_owned(),
            },
        )
    }

    fn toast(&self, _: &Permit, level: Level, text: &str) -> Result<(), Error> {
        self.tell_ui_within(
            &self.notices,
            Request::Toast {
                plugin: self.id.clone(),
                level,
                text: text.to_owned(),
            },
        )
    }

    fn clipboard_write(&self, _: &Permit, text: &str) -> Result<(), Error> {
        self.tell_ui_within(
            &self.notices,
            Request::Clipboard {
                plugin: self.id.clone(),
                text: text.to_owned(),
            },
        )
    }

    fn setting_get(&self, _: &Permit, key: &str) -> Result<Option<Value>, Error> {
        if self.secret_slot(key).is_some() {
            return Err(error(
                ErrorCode::Denied,
                "a secret is never handed to the plugin",
            ));
        }
        Ok(self.setting(key).map(value_in))
    }

    fn setting_set(&self, _: &Permit, key: &str, value: Value) -> Result<(), Error> {
        if self.secret_slot(key).is_some() {
            return Err(error(ErrorCode::Denied, "a secret is set by the user only"));
        }
        // Where the plugin may connect to is the user's decision, made on the settings page.
        if self.net_schema(key).is_some() {
            return Err(error(
                ErrorCode::Denied,
                "an address for the network is set by the user only",
            ));
        }
        if self.stopped.load(Ordering::SeqCst) {
            return Err(error(ErrorCode::Unavailable, "the plugin is stopped"));
        }
        self.within(&self.saves)?;
        let changed = self
            .set_setting(key, value_out(value))
            .map_err(|m| error(ErrorCode::Invalid, m))?;
        // The rows of a tree show on the open settings page at once.
        let tree = self
            .manifest
            .settings
            .iter()
            .flat_map(|s| &s.items)
            .any(|i| i.key == key && matches!(i.kind, SettingKind::Tree));
        if changed && (tree || !self.manifest.docks.enabled_by.is_empty()) {
            // Best effort: the value is saved either way; the contributions follow on the
            // next change of anything if the queue is full.
            let _ = self.tell_ui(Request::SettingChanged {
                plugin: self.id.clone(),
            });
        }
        Ok(())
    }

    fn timer_start(
        &self,
        _: &Permit,
        id: &str,
        interval_ms: u32,
        repeat: bool,
    ) -> Result<(), Error> {
        let every = Duration::from_millis(u64::from(interval_ms));
        lock(&self.timers).insert(
            id.to_owned(),
            Timer {
                every,
                repeat,
                next: Instant::now() + every,
            },
        );
        Ok(())
    }

    fn timer_cancel(&self, _: &Permit, id: &str) -> Result<(), Error> {
        lock(&self.timers).remove(id);
        Ok(())
    }

    fn register(&self, _: &Permit, contributions: Contributions) -> Result<(), Error> {
        let mut declared = lock(&self.declared);
        if declared.is_some() {
            return Err(error(ErrorCode::Unavailable, "already registered"));
        }
        crate::plugin::registration::check_registration(&self.manifest, &contributions)
            .map_err(|problems| error(ErrorCode::Invalid, problems.join("; ")))?;
        let docks = super::convert::contributions(&self.id, &contributions, &self.manifest)
            .map_err(|m| error(ErrorCode::Invalid, m))?;
        let counters = super::convert::counters(&self.id, &contributions);
        *declared = Some(Declared { docks, counters });
        Ok(())
    }

    fn refresh(&self, _: &Permit, id: &str) -> Result<(), Error> {
        self.tell_ui_within(
            &self.refreshes,
            Request::Refresh {
                plugin: self.id.clone(),
                id: id.to_owned(),
            },
        )
    }
}
