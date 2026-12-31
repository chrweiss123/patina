// SPDX-License-Identifier: GPL-3.0-or-later
//! The rights gate: no import of the plugin world works without a check.
//!
//! The app implements [`RightGate`] on top of the rights engine (`patina-rights`) and
//! [`HostApi`](crate::api::HostApi) on top of its own state. [`Gated`] sits between them and the
//! guests (WASM and Lua alike): it checks the size of what the plugin hands over, asks the gate,
//! and only then makes a [`Permit`] and calls the API. `Permit` cannot be made outside this
//! crate, so a `HostApi` method cannot be called without a decision of the gate.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use patina_ids::{PluginId, Right};

use crate::api::HostApi;
use crate::limits::*;
use crate::wit::patina::plugin::{env::Clock, net, types::*};

/// What the rights engine says about one use of a right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gate {
    Allow,
    /// Refused, with the reason (policy, not granted, ...).
    Deny(String),
    /// The user has to answer first. The call fails with `needs-approval`; the app shows the
    /// prompt and the plugin tries again later.
    Ask,
}

/// The rights engine as the host sees it. `resource` is what the right is used on (a target,
/// a command id, a secret name); it never holds a secret value.
pub trait RightGate: Send + Sync {
    fn check(&self, plugin: &PluginId, right: &Right, resource: Option<&str>) -> Gate;
}

/// The proof that [`RightGate::check`] said `Allow` for this plugin, right and resource.
/// Every [`HostApi`] method takes one.
#[derive(Debug)]
pub struct Permit {
    plugin: PluginId,
    right: Right,
    resource: Option<String>,
}

impl Permit {
    pub fn plugin(&self) -> &PluginId {
        &self.plugin
    }
    pub fn right(&self) -> &Right {
        &self.right
    }
    pub fn resource(&self) -> Option<&str> {
        self.resource.as_deref()
    }
}

/// The interfaces of the plugin world a plugin may import, each tied to a right family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Iface {
    Log,
    Net,
    Store,
    Secrets,
    Panes,
    Commands,
    Events,
    Toast,
    Clipboard,
    Settings,
    Timer,
    Docks,
    /// Language, time and time zone (7.1): no right, always open.
    Env,
    /// Files the user picks in a dialog (7.1).
    Files,
}

impl Iface {
    pub const ALL: [Iface; 14] = [
        Iface::Log,
        Iface::Net,
        Iface::Store,
        Iface::Secrets,
        Iface::Panes,
        Iface::Commands,
        Iface::Events,
        Iface::Toast,
        Iface::Clipboard,
        Iface::Settings,
        Iface::Timer,
        Iface::Docks,
        Iface::Env,
        Iface::Files,
    ];

    /// The name in the WIT file.
    pub fn name(self) -> &'static str {
        match self {
            Iface::Log => "log",
            Iface::Net => "net",
            Iface::Store => "store",
            Iface::Secrets => "secrets",
            Iface::Panes => "panes",
            Iface::Commands => "commands",
            Iface::Events => "events",
            Iface::Toast => "toast",
            Iface::Clipboard => "clipboard",
            Iface::Settings => "settings",
            Iface::Timer => "timer",
            Iface::Docks => "docks",
            Iface::Env => "env",
            Iface::Files => "files",
        }
    }

    /// The right a plugin must ask for (and be granted) to import the interface; it is the
    /// family of the rights the functions check (`net` is `net.fetch`; `panes` has four, any
    /// of them opens the interface and each function still checks its own).
    pub fn family(self) -> &'static str {
        match self {
            Iface::Log => "log",
            Iface::Net => "net",
            Iface::Store => "store",
            Iface::Secrets => "secrets",
            Iface::Panes => "pane",
            Iface::Commands => "commands",
            Iface::Events => "events",
            Iface::Toast => "ui.toast",
            Iface::Clipboard => "clipboard",
            Iface::Settings => "settings",
            Iface::Timer => "timer",
            Iface::Docks => "dock",
            Iface::Env => "env",
            Iface::Files => "files",
        }
    }

    /// The interface a right belongs to (`net.fetch` → `Net`, `dock.sidebar` → `Docks`).
    pub fn of_right(right: &Right) -> Option<Iface> {
        let r = right.0.as_str();
        Iface::ALL.into_iter().find(|i| {
            let f = i.family();
            r == f || r.strip_prefix(f).is_some_and(|rest| rest.starts_with('.'))
        })
    }

    /// The interface of an import name such as `patina:plugin/net@7.1.0`.
    pub fn of_import(name: &str) -> Option<Iface> {
        let rest = name.strip_prefix("patina:plugin/")?;
        let rest = rest.split('@').next()?;
        Iface::ALL.into_iter().find(|i| i.name() == rest)
    }
}

/// The interfaces a plugin may import: the rights it asked for in plugin.toml and the user
/// granted (the app builds it with [`Iface::of_right`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Allowed(pub BTreeSet<Iface>);

impl Allowed {
    pub fn all() -> Allowed {
        Allowed(Iface::ALL.into_iter().collect())
    }
    pub fn from_rights<'a>(rights: impl IntoIterator<Item = &'a Right>) -> Allowed {
        Allowed(rights.into_iter().filter_map(Iface::of_right).collect())
    }
    /// `env` is open to every plugin: it holds nothing sensitive (language, time, time zone).
    pub fn contains(&self, i: Iface) -> bool {
        i == Iface::Env || self.0.contains(&i)
    }
}

pub(crate) fn err(code: ErrorCode, message: impl Into<String>) -> Error {
    Error {
        code,
        message: message.into(),
    }
}

fn too_large(what: &str, max: usize) -> Error {
    err(
        ErrorCode::TooLarge,
        format!("{what} is longer than {max} bytes"),
    )
}

fn limit(what: &str, len: usize, max: usize) -> Result<(), Error> {
    if len > max {
        Err(too_large(what, max))
    } else {
        Ok(())
    }
}

/// The id of a file request: at most [`MAX_REQUEST_ID`] bytes, not empty, no control characters
/// (it comes back in the event of the answer).
fn request_id(id: &str) -> Result<(), Error> {
    limit("the id", id.len(), MAX_REQUEST_ID)?;
    if id.is_empty() || id.chars().any(char::is_control) {
        return Err(err(ErrorCode::Invalid, "the id is not valid"));
    }
    Ok(())
}

/// The imports of one plugin, checked: the one place that turns a plugin's request into a
/// [`HostApi`] call.
pub struct Gated {
    plugin: PluginId,
    api: Arc<dyn HostApi>,
    gate: Arc<dyn RightGate>,
    /// Whether `docks.register` is open (only during `init`).
    registering: AtomicBool,
    /// Whether the call that runs now began with something the user did (a command, a click in
    /// a view): `docks.open-view` needs no extra right then.
    interactive: AtomicBool,
    /// The timers started and not cancelled (ids), for the limit.
    timers: Mutex<BTreeMap<String, bool>>,
}

impl Gated {
    pub fn new(plugin: PluginId, api: Arc<dyn HostApi>, gate: Arc<dyn RightGate>) -> Gated {
        Gated {
            plugin,
            api,
            gate,
            registering: AtomicBool::new(false),
            interactive: AtomicBool::new(false),
            timers: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn plugin(&self) -> &PluginId {
        &self.plugin
    }

    /// Opens or closes `docks.register` (the guest does it around `init`).
    pub fn set_registering(&self, on: bool) {
        self.registering.store(on, Ordering::SeqCst);
    }

    /// The guest says that the call it runs now was started by the user (`on-command`, `on-ui`).
    pub fn set_interactive(&self, on: bool) {
        self.interactive.store(on, Ordering::SeqCst);
    }

    fn permit(&self, right: &str, resource: Option<&str>) -> Result<Permit, Error> {
        let right = Right(right.to_owned());
        match self.gate.check(&self.plugin, &right, resource) {
            Gate::Allow => Ok(Permit {
                plugin: self.plugin.clone(),
                right,
                resource: resource.map(str::to_owned),
            }),
            Gate::Deny(reason) => Err(err(
                ErrorCode::Denied,
                format!("the right {} is denied: {reason}", right.0),
            )),
            Gate::Ask => Err(err(
                ErrorCode::NeedsApproval,
                format!("the right {} needs the user's approval first", right.0),
            )),
        }
    }

    pub fn log(&self, level: Level, message: &str) {
        // A log line is never an error for the plugin: too long is cut, denied is dropped.
        let cut = message
            .char_indices()
            .nth(MAX_LOG)
            .map_or(message, |(i, _)| &message[..i]);
        if let Ok(p) = self.permit("log", None) {
            self.api.log(&p, level, cut);
        }
    }

    pub fn fetch(&self, req: net::Request) -> Result<net::Response, Error> {
        limit("the path", req.path.len(), MAX_PATH)?;
        limit("the target", req.target.len(), MAX_KEY)?;
        if !req.path.starts_with('/') {
            return Err(err(ErrorCode::Invalid, "the path starts with /"));
        }
        if req.headers.len() + req.secret_headers.len() > MAX_HEADERS {
            return Err(too_large("the headers", MAX_HEADERS));
        }
        if let Some(b) = &req.body {
            limit("the body", b.len(), MAX_REQUEST_BODY)?;
        }
        let p = self.permit("net.fetch", Some(&req.target))?;
        // Every secret the request names needs its own right.
        for s in &req.secret_headers {
            self.permit("secrets.use", Some(&s.secret))?;
        }
        let res = self.api.fetch(&p, req)?;
        limit("the response", res.body.len(), MAX_RESPONSE_BODY)?;
        Ok(res)
    }

    pub fn store_get(&self, key: &str) -> Result<Option<Vec<u8>>, Error> {
        limit("the key", key.len(), MAX_KEY)?;
        let p = self.permit("store", None)?;
        self.api.store_get(&p, key)
    }

    pub fn store_set(&self, key: &str, value: &[u8]) -> Result<(), Error> {
        limit("the key", key.len(), MAX_KEY)?;
        limit("the value", value.len(), MAX_VALUE)?;
        let p = self.permit("store", None)?;
        self.api.store_set(&p, key, value)
    }

    pub fn store_delete(&self, key: &str) -> Result<bool, Error> {
        limit("the key", key.len(), MAX_KEY)?;
        let p = self.permit("store", None)?;
        self.api.store_delete(&p, key)
    }

    pub fn store_keys(&self, prefix: &str) -> Result<Vec<String>, Error> {
        limit("the prefix", prefix.len(), MAX_KEY)?;
        let p = self.permit("store", None)?;
        self.api.store_keys(&p, prefix)
    }

    pub fn store_clear(&self) -> Result<(), Error> {
        let p = self.permit("store", None)?;
        self.api.store_clear(&p)
    }

    pub fn secret_has(&self, name: &str) -> Result<bool, Error> {
        limit("the name", name.len(), MAX_KEY)?;
        let p = self.permit("secrets.use", Some(name))?;
        self.api.secret_has(&p, name)
    }

    pub fn secret_names(&self) -> Result<Vec<String>, Error> {
        let p = self.permit("secrets.list", None)?;
        self.api.secret_names(&p)
    }

    pub fn pane_read_text(&self, pane: u64, lines: u32) -> Result<String, Error> {
        let p = self.permit("pane.read", Some(&pane.to_string()))?;
        self.api.pane_read_text(&p, pane, lines.min(MAX_READ_LINES))
    }

    pub fn pane_selection(&self, pane: u64) -> Result<Option<String>, Error> {
        let p = self.permit("pane.selection", Some(&pane.to_string()))?;
        self.api.pane_selection(&p, pane)
    }

    pub fn pane_cwd(&self, pane: u64) -> Result<Option<String>, Error> {
        let p = self.permit("pane.cwd", Some(&pane.to_string()))?;
        self.api.pane_cwd(&p, pane)
    }

    pub fn pane_send_text(&self, pane: u64, text: &str) -> Result<(), Error> {
        limit("the text", text.len(), MAX_SEND)?;
        let p = self.permit("pane.send", Some(&pane.to_string()))?;
        self.api.pane_send_text(&p, pane, text)
    }

    pub fn pane_host(&self, pane: u64) -> Result<Option<PaneHost>, Error> {
        let p = self.permit("pane.host", Some(&pane.to_string()))?;
        self.api.pane_host(&p, pane)
    }

    pub fn run_command(&self, id: &str, args: &[(String, String)]) -> Result<(), Error> {
        limit("the command id", id.len(), MAX_KEY)?;
        if args.len() > MAX_COMMAND_ARGS {
            return Err(too_large("the arguments", MAX_COMMAND_ARGS));
        }
        // A command of a plugin needs `commands.run`; one of Patina itself needs `commands.patina`
        // and is on the plugin's list in plugin.toml (checked by the gate on the resource).
        let right = if id.starts_with("plugin.") {
            "commands.run"
        } else {
            "commands.patina"
        };
        let p = self.permit(right, Some(id))?;
        self.api.run_command(&p, id, args)
    }

    pub fn events_subscribe(&self, kinds: &[String]) -> Result<(), Error> {
        if kinds.len() > MAX_EVENT_KINDS {
            return Err(too_large("the kinds", MAX_EVENT_KINDS));
        }
        // One right per kind; all or none.
        let mut permits = Vec::with_capacity(kinds.len());
        for k in kinds {
            limit("a kind", k.len(), MAX_KEY)?;
            // The language of the interface changing is no secret and needs no right (API 7.1).
            if k == LOCALE_EVENT {
                continue;
            }
            permits.push(self.permit(&format!("events.{k}"), None)?);
        }
        self.api.events_subscribe(&permits, kinds)
    }

    pub fn events_publish(&self, name: &str, data: &str) -> Result<(), Error> {
        limit("the name", name.len(), MAX_KEY)?;
        limit("the data", data.len(), MAX_INPUT_TEXT)?;
        let p = self.permit("events.publish", None)?;
        self.api.events_publish(&p, name, data)
    }

    pub fn toast(&self, level: Level, text: &str) -> Result<(), Error> {
        limit("the text", text.len(), MAX_TOAST)?;
        let p = self.permit("ui.toast", None)?;
        self.api.toast(&p, level, text)
    }

    pub fn clipboard_write(&self, text: &str) -> Result<(), Error> {
        limit("the text", text.len(), MAX_CLIPBOARD)?;
        let p = self.permit("clipboard.write", None)?;
        self.api.clipboard_write(&p, text)
    }

    pub fn setting_get(&self, key: &str) -> Result<Option<Value>, Error> {
        limit("the key", key.len(), MAX_KEY)?;
        let p = self.permit("settings", Some(key))?;
        self.api.setting_get(&p, key)
    }

    pub fn setting_set(&self, key: &str, value: Value) -> Result<(), Error> {
        limit("the key", key.len(), MAX_KEY)?;
        if let Value::Text(t) = &value {
            limit("the value", t.len(), MAX_VALUE)?;
        }
        let p = self.permit("settings", Some(key))?;
        self.api.setting_set(&p, key, value)
    }

    pub fn timer_start(&self, id: &str, interval_ms: u32, repeat: bool) -> Result<(), Error> {
        limit("the id", id.len(), MAX_KEY)?;
        if id.is_empty() || interval_ms < MIN_TIMER_MS {
            return Err(err(
                ErrorCode::Invalid,
                format!("a timer has an id and an interval of at least {MIN_TIMER_MS} ms"),
            ));
        }
        let p = self.permit("timer", None)?;
        let mut timers = self.timers.lock().unwrap_or_else(|e| e.into_inner());
        if !timers.contains_key(id) && timers.len() >= MAX_TIMERS {
            return Err(err(
                ErrorCode::TooLarge,
                format!("more than {MAX_TIMERS} timers"),
            ));
        }
        self.api.timer_start(&p, id, interval_ms, repeat)?;
        // A one-shot timer is counted until it fires or is cancelled: the app calls `timer_fired`.
        timers.insert(id.to_owned(), repeat);
        Ok(())
    }

    pub fn timer_cancel(&self, id: &str) -> Result<(), Error> {
        limit("the id", id.len(), MAX_KEY)?;
        let p = self.permit("timer", None)?;
        self.api.timer_cancel(&p, id)?;
        self.timers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        Ok(())
    }

    /// The app tells that a one-shot timer has fired (it is no longer counted).
    pub fn timer_fired(&self, id: &str) {
        let mut timers = self.timers.lock().unwrap_or_else(|e| e.into_inner());
        if timers.get(id) == Some(&false) {
            timers.remove(id);
        }
    }

    pub fn register(&self, c: Contributions) -> Result<(), Error> {
        if !self.registering.load(Ordering::SeqCst) {
            return Err(err(
                ErrorCode::Unavailable,
                "contributions are registered during init only",
            ));
        }
        crate::check::check_contributions(&c).map_err(|m| err(ErrorCode::Invalid, m))?;
        // One right per kind used; all or none.
        let mut kinds: Vec<&str> = Vec::new();
        let mut used = |n: usize, right: &'static str| {
            if n > 0 {
                kinds.push(right);
            }
        };
        used(c.views.len(), "dock.sidebar");
        used(c.pane_types.len(), "dock.pane");
        used(
            c.bar_items
                .iter()
                .filter(|b| b.bar == Bar::PaneHeader)
                .count(),
            "dock.pane.header",
        );
        used(
            c.bar_items
                .iter()
                .filter(|b| b.bar == Bar::PaneFooter)
                .count(),
            "dock.pane.footer",
        );
        used(
            c.bar_items.iter().filter(|b| b.bar == Bar::TopBar).count(),
            "dock.topbar",
        );
        used(
            c.bar_items
                .iter()
                .filter(|b| b.bar == Bar::StatusBar)
                .count(),
            "dock.statusbar",
        );
        used(c.marks.len(), "dock.mark");
        used(c.hovers.len(), "dock.hover");
        used(c.menu.len(), "dock.menu");
        used(c.commands.len() + c.bindings.len(), "dock.command");
        used(c.settings.len(), "dock.settings");
        for right in &kinds {
            self.permit(right, None)?;
        }
        // The permit names the whole registration; each kind was checked above.
        let p = Permit {
            plugin: self.plugin.clone(),
            right: Right("dock.register".to_owned()),
            resource: None,
        };
        self.api.register(&p, c)
    }

    pub fn refresh(&self, id: &str) -> Result<(), Error> {
        limit("the id", id.len(), MAX_KEY)?;
        let p = self.permit("dock.refresh", Some(id))?;
        self.api.refresh(&p, id)
    }

    /// Opens one of the plugin's own sidebar views: the right to have a sidebar, and after
    /// something the user did, nothing more; at any other time `dock.open` too.
    pub fn open_view(&self, id: &str) -> Result<(), Error> {
        limit("the id", id.len(), MAX_KEY)?;
        let p = self.permit("dock.sidebar", Some(id))?;
        if !self.interactive.load(Ordering::SeqCst) {
            self.permit("dock.open", Some(id))?;
        }
        self.api.open_view(&p, id)
    }

    pub fn clock(&self) -> Clock {
        self.api.clock()
    }

    pub fn language(&self) -> String {
        self.api.language()
    }

    pub fn files_open(&self, id: &str, title: &str, extensions: &[String]) -> Result<(), Error> {
        request_id(id)?;
        limit("the title", title.len(), MAX_TITLE)?;
        if extensions.len() > MAX_FILE_EXTENSIONS
            || extensions.iter().any(|e| {
                e.is_empty() || e.len() > 16 || !e.bytes().all(|b| b.is_ascii_alphanumeric())
            })
        {
            return Err(err(
                ErrorCode::Invalid,
                "the extensions are letters and digits",
            ));
        }
        let p = self.permit("files.dialog", Some("open"))?;
        self.api.files_open(&p, id, title, extensions)
    }

    pub fn files_save(
        &self,
        id: &str,
        title: &str,
        suggested: &str,
        data: &[u8],
    ) -> Result<(), Error> {
        request_id(id)?;
        limit("the title", title.len(), MAX_TITLE)?;
        limit("the file name", suggested.len(), MAX_FILE_NAME)?;
        // A name, not a path: the user chooses the folder.
        if suggested.is_empty()
            || suggested == "."
            || suggested == ".."
            || suggested
                .chars()
                .any(|c| c.is_control() || c == '/' || c == '\\')
        {
            return Err(err(ErrorCode::Invalid, "the file name is not a plain name"));
        }
        limit("the data", data.len(), MAX_FILE)?;
        let p = self.permit("files.dialog", Some("save"))?;
        self.api.files_save(&p, id, title, suggested, data)
    }

    pub fn files_take(&self, id: &str) -> Result<Option<Vec<u8>>, Error> {
        request_id(id)?;
        let p = self.permit("files.dialog", Some("open"))?;
        self.api.files_take(&p, id)
    }
}
