// SPDX-License-Identifier: MIT OR Apache-2.0
//! A small SDK for Patina plugins (plugin API version 6; plugins of API 1 to 5 work as before).
//!
//! A plugin is a WebAssembly module. Patina calls it with one JSON request and reads one JSON
//! answer; this crate has the types for both and, with [`patina_plugin!`], the two exported
//! functions Patina calls. A plugin is just a function:
//!
//! ```
//! use patina_plugin_sdk::display::{Level, Notice};
//! use patina_plugin_sdk::{Call, Request, Response};
//!
//! fn handle(request: &Request) -> Response {
//!     match request.call() {
//!         // Once after loading: start a timer.
//!         Call::Start => Response::empty().timer("poll", 60),
//!         Call::Timer(_) => Response::notice(Notice::new("Still here", Level::Info)),
//!         Call::Status => Response::status("All good", 10),
//!         _ => Response::empty(),
//!     }
//! }
//!
//! patina_plugin_sdk::patina_plugin!(handle);
//! # fn main() {}
//! ```
//!
//! API 2 adds HTTPS requests that Patina makes for the plugin ([`Fetch`], answered in a
//! `fetched` call), a periodic `refresh` call and data channels between plugins
//! ([`Response::publish`], [`Request::channel`]). Plugins can also take part in the user's rules:
//! get their events (right `rule.events`) and suggest rules ([`RuleSuggestion`], right
//! `rule.suggest`). A plugin can have settings fields the user fills in (`[[setting]]` in the
//! manifest): every request carries their values ([`Request::setting_text`] and its siblings),
//! and a request can carry the token of a secret field ([`Fetch::secret_named`]). With the right
//! `pane.git` (Patina 2.0) requests carry the Git repository of the focused pane
//! ([`Request::git`]).
//!
//! API 3 (Patina 2.0) adds:
//! - timers the plugin starts itself ([`Response::timer`], [`Call::Start`], [`Call::Timer`]) and
//!   the clock in every request ([`Request::now_ms`], [`Request::tz`]);
//! - a key-value store of the plugin's own that stays across calls and restarts ([`store`]);
//! - notices, its own header element and desktop notifications ([`display`],
//!   [`Response::notice`], [`Response::header`], [`Action::Notify`]);
//! - a subtitle and a severity badge for hosts ([`Host::subtitle`], [`Host::severity`]);
//! - sidebars and forms the plugin describes and Patina draws ([`panel`], [`form`],
//!   [`Call::Panel`]);
//! - files through Patina's save and open dialog ([`Response::save_text`],
//!   [`Response::open_file`], [`Call::File`]);
//! - larger answers and responses, own timeouts per request ([`Fetch::timeout`]) and gzip.
//!
//! API 4 (Patina 2.2) adds what a plugin puts into Patina's interface ([`extend`]): context
//! menu entries ([`Call::Menu`]), cards on host names ([`Call::Hover`], [`Response::card`]),
//! badges in pane headers ([`Response::pane_badges`]) and default shortcuts of commands.
//!
//! API 5 (Patina 2.3.1) adds the free layout of sidebars ([`layout`]): rows, columns, grids,
//! texts in spans, badges, chips, tiles, buttons, inputs and keyed lists that Patina
//! virtualises ([`Response::layout`]), updates of only what changed ([`Response::update`]) and
//! their events (`Click` with the list item, `Remove`, `Change`, `Toggle` in
//! [`panel::PanelEvent`]).
//!
//! API 6 (Patina 2.6) adds IOC enrichment ([`enrich`]): the values the user ticks in Patina's
//! IOC card ([`Call::Enrich`], right `ioc.enrich`) and the plugin's verdicts on them
//! ([`Response::enrich`]).
//!
//! The manifest's `api` decides what Patina sends and accepts, not this crate: a plugin built
//! with this version may keep an older `api` (3, 2 or 1) in its manifest and simply not use what
//! later versions added. Patina then sends requests of that version, and refuses (or ignores)
//! anything of a later version in an answer. The [`store`] functions are the only imports of a
//! module, and only a plugin of API 3 or later may use them.
//!
//! What Patina does with the answer depends on the rights the user granted: everything is checked
//! again on Patina's side, so the limits ([`limits`]) are there to help, not to trust.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub mod display;
pub mod enrich;
pub mod extend;
mod file;
pub mod form;
mod hidden;
pub mod layout;
pub mod limits;
pub mod panel;
mod rules;
pub use file::{decode_base64, encode_base64, FileRequest, FileResult, OpenFile, SaveFile};
pub mod store;
use hidden::hidden;
pub use limits::*;
pub use rules::RuleSuggestion;

/// The highest plugin API version this crate speaks (`api` in the manifest and in every request).
/// Requests of API 1 to 5 are handled too.
pub const API: u32 = 6;

/// What Patina asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Request {
    pub api: u32,
    /// What kind of call this is: `command`, `hosts`, `status`, `timer`, `panel`, … (see
    /// [`Request::call`]).
    pub call: String,
    /// The user's language: `en` or `de`.
    #[serde(default)]
    pub lang: String,
    /// The command's id (from the manifest) for a `command` call.
    #[serde(default)]
    pub command: Option<String>,
    /// The active pane, only for commands of a plugin with the right `screen.read`.
    #[serde(default)]
    pub pane: Option<Pane>,
    /// What the active pane shows (at most 64 KiB), only with `screen.read`.
    #[serde(default)]
    pub screen: Option<String>,
    /// The selection in the active pane (at most 64 KiB), only with `screen.read`.
    #[serde(default)]
    pub selection: Option<String>,
    /// The call a `fetched` call follows: `command`, `status` or `refresh` (API 2); `timer`,
    /// `start` or `panel` (API 3).
    #[serde(default, rename = "for")]
    pub for_call: Option<String>,
    /// What the answer that asked for the requests kept (`fetched`, API 2).
    #[serde(default)]
    pub state: Option<String>,
    /// The responses to the requests, in the order of the answer (`fetched`, API 2).
    #[serde(default)]
    pub responses: Vec<FetchResponse>,
    /// The data channels the plugin may read, by full name (`<plugin>.<channel>`): its own and
    /// the ones of other plugins the user approved, if they hold data (API 2; never in a
    /// `fetched` call).
    #[serde(default)]
    pub channels: BTreeMap<String, ChannelValue>,
    /// The event of a rule for a `rule_event` call (API 2, right `rule.events`).
    #[serde(default)]
    pub rule_event: Option<RuleEvent>,
    /// The values of the plugin's settings fields, by key: a string for a text or choice field,
    /// a number, `true`/`false` for a switch, a list of strings (API 2, Patina 0.12; never the
    /// secret fields). See [`Request::setting_text`] and its siblings.
    #[serde(default)]
    pub settings: BTreeMap<String, serde_json::Value>,
    /// The Git repository of the focused pane's folder, only in `command`, `status` and
    /// `refresh` calls of a plugin with the right `pane.git` (API 2, Patina 2.0). Missing
    /// without the right, for a remote (ssh) pane, outside a repository, or when the user
    /// switched Patina's Git info off.
    #[serde(default)]
    pub git: Option<PaneGit>,
    /// The sidebar's id (from the manifest's `[[panel]]`) in a `panel` call and in the
    /// `fetched` calls that follow it (API 3, right `panel`).
    #[serde(default)]
    pub panel: Option<String>,
    /// What the user did in the sidebar, in a `panel` call (API 3): see
    /// [`Request::panel_event`]; a form's event reads with [`form::FormEvent`].
    #[serde(default)]
    pub event: Option<serde_json::Value>,
    /// The outcome of a save or open dialog, in a `file` call (API 3): see [`Call::File`].
    #[serde(default)]
    pub file: Option<FileResult>,
    /// The name of the timer of a `timer` call (API 3, see [`Response::timer`]).
    #[serde(default)]
    pub timer: Option<String>,
    /// The current time, UTC, in milliseconds since 1970 (API 3, every request).
    #[serde(default)]
    pub now_ms: Option<u64>,
    /// The local time zone of the user's computer (API 3, every request).
    #[serde(default)]
    pub tz: Option<TimeZone>,
    /// The entry of a `menu` call (API 4, from the manifest's `[[menu]]`) and what it is for:
    /// `pane`, `selection` or `host`.
    #[serde(default)]
    pub menu: Option<String>,
    #[serde(default)]
    pub on: Option<String>,
    /// Whether the pane of a `menu` call is live (API 4).
    #[serde(default)]
    pub live: Option<bool>,
    /// The host name of a host entry's `menu` call or of a `hover` call (API 4, never the user).
    #[serde(default)]
    pub host: Option<String>,
    /// The button of a `card_action` call and what its card was made for (API 5).
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub card: Option<CardContext>,
    /// The values of an `enrich` call (API 6, right `ioc.enrich`): see [`Call::Enrich`].
    #[serde(default)]
    pub iocs: Vec<enrich::Ioc>,
}

/// What a card was made for, in a `card_action` call (API 5).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct CardContext {
    /// The host name of the `hover` call the card answered (lower case).
    #[serde(default)]
    pub host: String,
}

/// The local time zone (API 3).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct TimeZone {
    /// The IANA name (`Europe/Berlin`), when Patina knows it.
    #[serde(default)]
    pub name: Option<String>,
    /// Seconds east of UTC at the time of the request (3600 for CET, 7200 for CEST).
    pub offset_secs: i32,
}

/// The Git repository of the focused pane (right `pane.git`), as Patina read it with read-only
/// git commands.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct PaneGit {
    /// The local branch; missing when HEAD is detached.
    #[serde(default)]
    pub branch: Option<String>,
    /// The name of the upstream branch on its remote, without the remote's name (`feature/x`,
    /// not `origin/feature/x`); missing without an upstream.
    #[serde(default)]
    pub upstream: Option<String>,
    /// The remote of the upstream (else `origin`); missing when there is none or its URL is not
    /// one Patina understands. Never carries credentials.
    #[serde(default)]
    pub remote: Option<GitRemote>,
}

/// Where a remote is: `github.com` and `owner/repo` for `git@github.com:owner/repo.git`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct GitRemote {
    /// The server: a lowercase DNS name, without port and user.
    pub host: String,
    /// The repository path, without leading or trailing `/` and without `.git`.
    pub path: String,
}

impl PaneGit {
    /// The branch on the remote: the upstream, else the local branch (`None`: detached HEAD
    /// without an upstream).
    pub fn remote_branch(&self) -> Option<&str> {
        self.upstream.as_deref().or(self.branch.as_deref())
    }
}

/// What one of the user's rules hands the plugin (a `rule_event` call). The answer may only show
/// a status hint.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct RuleEvent {
    /// The rule's name.
    pub rule: String,
    /// `output`, `command_end`, `connection` or `channel`.
    pub trigger: String,
    /// For a connection: `opened`, `closed` or `failed`.
    #[serde(default)]
    pub event: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub live: bool,
    #[serde(default)]
    pub exit: Option<i32>,
    /// The command line, only with the right `screen.read`.
    #[serde(default)]
    pub command: Option<String>,
    /// The values of the rule's pattern (`match`, `g1`, named groups, …), only with
    /// `screen.read`.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    /// For a channel rule, if the plugin may read the channel: its full name and data.
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub data: Option<serde_json::Value>,
}

/// What a channel holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ChannelValue {
    /// The data of the last publish.
    pub data: serde_json::Value,
    /// When it was published (Unix seconds).
    pub updated: u64,
}

/// The response to one request (in a `fetched` call): the server's answer, or why there is none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct FetchResponse {
    /// The id the request had.
    pub id: String,
    /// The HTTP status, when the server answered.
    #[serde(default)]
    pub status: Option<u16>,
    /// The content type the server named.
    #[serde(default, rename = "type")]
    pub content_type: Option<String>,
    /// Where a redirect points (3xx; Patina follows none).
    #[serde(default)]
    pub location: Option<String>,
    /// The body as text (at most [`MAX_BODY`] bytes; the plugin's token replaced with `•••`).
    #[serde(default)]
    pub body: Option<String>,
    /// Why there is no answer: `refused`, `rate-limited`, `timeout`, `tls`, `connect`,
    /// `too-large`, `not-text`, `secret-missing`, `secret-locked`, `secret-unavailable` or
    /// `failed`.
    #[serde(default)]
    pub error: Option<String>,
}

impl FetchResponse {
    /// The server answered with a status of 200 to 299.
    pub fn ok(&self) -> bool {
        self.status
            .is_some_and(|status| (200..300).contains(&status))
    }

    /// The body read as JSON of type `T` (`None` without a body, or when it is not that).
    pub fn json<T: DeserializeOwned>(&self) -> Option<T> {
        serde_json::from_str(self.body.as_deref()?).ok()
    }
}

/// The active pane when the user started a command.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Pane {
    /// The pane is connected to a live host (Patina asks before anything is typed there).
    pub live: bool,
    /// The host the pane is connected to, if any.
    pub host: Option<String>,
}

/// The kind of a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call<'a> {
    /// The user started the command with this id (right `palette`).
    Command(&'a str),
    /// Hosts for quick connect (right `hosts`).
    Hosts,
    /// Snippets, asked for once after loading (right `snippets`).
    Snippets,
    /// Every `status_interval` seconds (right `status`). Never types anything.
    Status,
    /// Every `refresh_interval` seconds (API 2), for example to fetch something. Never types
    /// anything.
    Refresh,
    /// The responses to the requests of the answer to this call (`command`, `status` or
    /// `refresh`, API 2; `timer`, `start` or `panel`, API 3): see [`Request::response`].
    Fetched(&'a str),
    /// One of the user's rules hands the plugin an event (API 2, right `rule.events`); the
    /// answer may only show a status hint.
    RuleEvent(&'a RuleEvent),
    /// Rules to suggest, asked for once after loading (API 2, right `rule.suggest`): answer
    /// with [`Response::rules`].
    Rules,
    /// The user saved or opened the file an answer asked for, or cancelled (API 3): see
    /// [`Response::save_text`] and [`Response::open_file`]. The answer may do what a command's
    /// may.
    File(&'a FileResult),
    /// Once after loading (API 3): the place to start timers ([`Response::timer`]). Like
    /// `refresh`, it may fetch and publish but never types anything.
    Start,
    /// A tick of the plugin's timer with this name (API 3). Like `refresh`, it may fetch and
    /// publish but never types anything.
    Timer(&'a str),
    /// Sidebar `id` was opened or the user did something in it (API 3, right `panel`): see
    /// [`Request::panel_event`]; answer with [`Response::panel`] and actions.
    Panel(&'a str),
    /// The user clicked the context menu entry with this id (API 4, rights `menu.pane`,
    /// `menu.selection`, `menu.host`): [`Request::on`] says what it is for, a selection entry
    /// carries [`Request::selection`], a host entry [`Request::host`]. Answer as for a command;
    /// it makes no requests.
    Menu(&'a str),
    /// The pointer rests on this host name (API 4, right `hover.host`): answer with
    /// [`Response::card`] (or [`Response::empty`] for none). It makes no requests.
    Hover(&'a str),
    /// The user clicked button `action` of the plugin's card for `host` (API 5, right
    /// `hover.host`, see [`extend::Card::action`]). Answer as for a command; it may also open
    /// one of the plugin's sidebars ([`Action::OpenPanel`]). It makes no requests.
    CardAction { action: &'a str, host: &'a str },
    /// The user asks about these indicators of compromise (API 6, right `ioc.enrich`): answer
    /// with [`Response::enrich`]. It may fetch first (the `fetched` call has `for` =
    /// `"enrich"`); it never types anything.
    Enrich(&'a [enrich::Ioc]),
    /// A call this crate does not know (a newer Patina): answer with [`Response::empty`].
    Other,
}

impl Request {
    pub fn call(&self) -> Call<'_> {
        match self.call.as_str() {
            "command" => Call::Command(self.command.as_deref().unwrap_or_default()),
            "hosts" => Call::Hosts,
            "snippets" => Call::Snippets,
            "status" => Call::Status,
            "refresh" => Call::Refresh,
            "fetched" => Call::Fetched(self.for_call.as_deref().unwrap_or_default()),
            "rule_event" => match &self.rule_event {
                Some(event) => Call::RuleEvent(event),
                None => Call::Other,
            },
            "rules" => Call::Rules,
            "file" => match &self.file {
                Some(file) => Call::File(file),
                None => Call::Other,
            },
            "start" => Call::Start,
            "timer" => Call::Timer(self.timer.as_deref().unwrap_or_default()),
            "panel" => Call::Panel(self.panel.as_deref().unwrap_or_default()),
            "menu" => Call::Menu(self.menu.as_deref().unwrap_or_default()),
            "hover" => Call::Hover(self.host.as_deref().unwrap_or_default()),
            "card_action" => Call::CardAction {
                action: self.action.as_deref().unwrap_or_default(),
                host: self.card.as_ref().map_or("", |card| card.host.as_str()),
            },
            "enrich" => Call::Enrich(&self.iocs),
            _ => Call::Other,
        }
    }

    /// What the user did in the sidebar (a `panel` call); `None` in other calls.
    pub fn panel_event(&self) -> Option<panel::PanelEvent> {
        serde_json::from_value(self.event.clone()?).ok()
    }

    /// A form's event in a `panel` call (`form_change`, `form_submit`, `form_cancel`).
    pub fn form_event(&self) -> Option<form::FormEvent> {
        let event = self.event.as_ref()?;
        if !event.get("event")?.as_str()?.starts_with("form_") {
            return None;
        }
        serde_json::from_value(event.clone()).ok()
    }

    /// The data of the channel `name` (`<plugin>.<channel>`), if the plugin may read it and it
    /// holds any.
    pub fn channel(&self, name: &str) -> Option<&serde_json::Value> {
        self.channels.get(name).map(|value| &value.data)
    }

    /// The response to the request with the id `id` (in a `fetched` call).
    pub fn response(&self, id: &str) -> Option<&FetchResponse> {
        self.responses.iter().find(|response| response.id == id)
    }

    /// Whether the user reads German (for texts the plugin shows).
    pub fn german(&self) -> bool {
        self.lang == "de"
    }

    /// The selection, if there is one that is not only white space.
    pub fn selection(&self) -> Option<&str> {
        self.selection
            .as_deref()
            .filter(|text| !text.trim().is_empty())
    }

    /// The value of the text or choice field `key` (`None`: no such field, or another kind).
    pub fn setting_text(&self, key: &str) -> Option<&str> {
        self.settings.get(key)?.as_str()
    }

    /// The value of the number field `key`.
    pub fn setting_number(&self, key: &str) -> Option<i64> {
        self.settings.get(key)?.as_i64()
    }

    /// The value of the switch `key`.
    pub fn setting_switch(&self, key: &str) -> Option<bool> {
        self.settings.get(key)?.as_bool()
    }

    /// The entries of the list field `key`, or the chosen values of the multi-select `key`
    /// (API 5) (empty: none, no such field, or another kind).
    pub fn setting_list(&self, key: &str) -> Vec<&str> {
        self.settings
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map(|items| items.iter().filter_map(serde_json::Value::as_str).collect())
            .unwrap_or_default()
    }
}

/// A host for quick connect.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Host {
    /// A host name or address (Patina drops anything ssh would not take as one).
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// `ssh` (the default) or `tsh`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connect: Option<String>,
    /// API 3: one line under or beside the host in quick connect and the host cockpit
    /// (at most 160 characters are shown).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// API 3: the colour of the host's badge (none: no badge).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    /// API 3: the badge's text, such as `2 crit` (at most 24 characters are shown; without it
    /// the badge names the severity). Only shown with a severity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
}

/// How urgent a host's state is (API 3): the colour of its badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    None,
    Info,
    Warning,
    Critical,
}

impl Host {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            user: None,
            connect: None,
            subtitle: None,
            severity: None,
            badge: None,
        }
    }

    pub fn user(mut self, user: &str) -> Self {
        self.user = Some(user.to_owned());
        self
    }

    /// A one-line subtitle (API 3; Patina ignores it for an older manifest).
    pub fn subtitle(mut self, subtitle: &str) -> Self {
        self.subtitle = Some(subtitle.to_owned());
        self
    }

    /// A severity badge with an optional short text (API 3).
    pub fn severity(mut self, severity: Severity, badge: Option<&str>) -> Self {
        self.severity = Some(severity);
        self.badge = badge.map(str::to_owned);
        self
    }
}

/// A snippet. Plugin snippets never press Enter: the user always sees the text first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Snippet {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub text: String,
    /// Where it is offered (empty: everywhere), as for the user's own snippets.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub host_lists: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

/// Where a send action types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    /// The pane that was active when the command was started.
    Active,
    /// The next pane of that tab.
    Next,
}

/// Something Patina should do. Which call may answer with which action is noted at each one; the
/// `fetched` calls that follow a call may do what it may.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Type text into a pane (right `pane.send`; only from a command). A live pane or several
    /// panes ask the user first.
    Send {
        to: Target,
        text: String,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        enter: bool,
    },
    /// A short hint in the header (right `status`), for `secs` seconds (1 to 300).
    Status { text: String, secs: u32 },
    /// Data for the plugin's channel `channel` (its short name from the manifest; right
    /// `channel.publish`, API 2): at most [`MAX_CHANNEL_DATA`] bytes of JSON, one value per
    /// channel in [`PUBLISH_SECONDS`] seconds, only from `status` and `refresh` calls (never from
    /// a command). API 4: also from `panel` calls, and from commands of a plugin without the
    /// right `screen.read`.
    Publish {
        channel: String,
        data: serde_json::Value,
    },
    /// A notice at the bottom of the window (API 3, from any call).
    Notice(display::Notice),
    /// The plugin's element in the header, or `None` to take it away (API 3, right `status`).
    Header(Option<display::Header>),
    /// A desktop notification (API 3, right `notify`).
    Notify(display::Desktop),
    /// Open a pane to a host the way of Patina's host picker (only in answers to `panel` calls,
    /// API 3): ssh, or `tsh` as `connect`. API 4: where it opens (`target`), and `live` protects
    /// the pane as a live host whatever its name.
    #[serde(rename = "open_host")]
    OpenHost {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        user: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        connect: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<panel::HostTarget>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        live: bool,
    },
    /// The plugin's own page in Patina's settings (API 4, only in answers to `panel` calls the
    /// user started).
    #[serde(rename = "open_settings")]
    OpenSettings {},
    /// Text to the clipboard, through Patina's clipboard history (API 4, right `clipboard`,
    /// only in answers to a click in the sidebar: a button, tile or badge, a row action or a
    /// submit, never to `open`): at most 64 KiB, no control characters but line breaks and tabs.
    Copy { text: String },
    /// Put one line into the input editor of the focused pane, never Enter (only in answers to
    /// `panel` calls, API 3): no control characters, at most [`MAX_SEND`] bytes.
    Input { text: String },
    /// Run one of the plugin's own palette commands, with that command's rights (only in
    /// answers to `panel` calls the user started: opening, a button, a row action, a submit).
    Command { id: String },
    /// Show another of the plugin's sidebars (only in answers to `panel` calls). API 5: also in
    /// answers to the calls the user started: a command (palette or shortcut), a context menu
    /// entry, a card's button. The id must be one of the manifest's `[[panel]]`s, else Patina
    /// refuses the whole answer.
    #[serde(rename = "open_panel")]
    OpenPanel { id: String },
    /// The line at the foot of the plugin's settings page, or `None` to take it away (API 5,
    /// from any call that may show a notice). Patina keeps it while the plugin runs.
    #[serde(rename = "settings_footer")]
    SettingsFooter(Option<display::Footer>),
    /// Read the plugin's own sidebar `id` again where it is open (API 5, from any call that may
    /// show a notice, such as a timer's): Patina sends a `panel` call with
    /// [`PanelEvent::Refresh`](panel::PanelEvent::Refresh), and nothing while the sidebar is not
    /// open anywhere. One waiting refresh replaces another. The id must be one of the
    /// manifest's `[[panel]]`s, else Patina refuses the whole answer.
    #[serde(rename = "refresh_panel")]
    RefreshPanel { id: String },
}

/// A request for Patina to make (API 2, right `network`): HTTPS to a server of the manifest's
/// `[network]` that the user approved. The plugin gets the response in a `fetched` call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Fetch {
    /// A name for the response (`[a-z0-9-]`, unique in the answer).
    pub id: String,
    /// `GET` or `POST`.
    pub method: String,
    pub url: String,
    /// `accept`, `accept-language`, `content-type`, `if-none-match`, `if-modified-since` and
    /// `x-*` only (at most [`MAX_HEADERS`]).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// The body of a POST request (text, at most [`MAX_REQUEST_BODY`] bytes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Which token Patina adds, only for the servers it is meant for; the plugin never sees it.
    #[serde(skip_serializing_if = "FetchSecret::is_none")]
    pub secret: FetchSecret,
    /// API 3: how long the whole request may take, in seconds ([`MIN_TIMEOUT_SECS`] to
    /// [`MAX_TIMEOUT_SECS`]; default: the manifest's `[network] timeout`, else 60).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
    /// API 3: how long setting up the connection may take, in seconds (default: the manifest's
    /// `[network] connect_timeout`, else 10).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connect_timeout: Option<u32>,
}

/// The token a request carries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FetchSecret {
    #[default]
    None,
    /// The plugin's token (`[secret]` in the manifest): `"secret": true`.
    Token,
    /// The token of the secret settings field with this key: `"secret": "<key>"` (Patina 0.12).
    Field(String),
}

impl FetchSecret {
    pub fn is_none(&self) -> bool {
        *self == FetchSecret::None
    }
}

impl Serialize for FetchSecret {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            FetchSecret::None => serializer.serialize_bool(false),
            FetchSecret::Token => serializer.serialize_bool(true),
            FetchSecret::Field(key) => serializer.serialize_str(key),
        }
    }
}

impl Fetch {
    /// A GET request.
    pub fn get(id: &str, url: &str) -> Self {
        Self {
            id: id.to_owned(),
            method: "GET".to_owned(),
            url: url.to_owned(),
            headers: BTreeMap::new(),
            body: None,
            secret: FetchSecret::None,
            timeout: None,
            connect_timeout: None,
        }
    }

    /// A POST request with `body`.
    pub fn post(id: &str, url: &str, body: &str) -> Self {
        Self {
            method: "POST".to_owned(),
            body: Some(body.to_owned()),
            ..Self::get(id, url)
        }
    }

    /// With the plugin's token (`[secret]` in the manifest).
    pub fn secret(mut self) -> Self {
        self.secret = FetchSecret::Token;
        self
    }

    /// With the token of the secret settings field `key` (Patina 0.12).
    pub fn secret_named(mut self, key: &str) -> Self {
        self.secret = FetchSecret::Field(key.to_owned());
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.insert(name.to_owned(), value.to_owned());
        self
    }

    /// API 3: the whole request may take `secs` seconds (1 to 300; out of range: refused).
    pub fn timeout(mut self, secs: u32) -> Self {
        self.timeout = Some(secs);
        self
    }

    /// API 3: setting up the connection may take `secs` seconds (1 to 300).
    pub fn connect_timeout(mut self, secs: u32) -> Self {
        self.connect_timeout = Some(secs);
        self
    }
}

/// The answer to a call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Response {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosts: Option<Vec<Host>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippets: Option<Vec<Snippet>>,
    /// Suggested rules (at most [`MAX_RULE_SUGGESTIONS`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<RuleSuggestion>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    /// Shown to the user as the plugin's error (one line). For anything that is not an error use
    /// a notice ([`Response::notice`]) instead (API 3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Requests for Patina to make (API 2, at most [`MAX_FETCHES`]); an answer with requests
    /// holds nothing else.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fetch: Vec<Fetch>,
    /// What the `fetched` call gets back (at most [`MAX_STATE`] bytes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// What the sidebar shows, in an answer to a `panel` call (API 3; `None`: it keeps what it
    /// shows).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<Vec<panel::Element>>,
    /// A layout tree for the sidebar (API 5; never together with `panel` or `update`): see
    /// [`Response::layout`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<layout::Node>,
    /// Updates to the layout tree the sidebar shows (API 5): see [`Response::update`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<Vec<layout::Update>>,
    /// A file to save or to open through Patina's dialog (API 3; see [`Response::save_text`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<FileRequest>,
    /// Timers to start, change or stop (API 3; at most [`MAX_TIMERS`]): see [`Response::timer`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub timers: Vec<Timer>,
    /// The badges for the panes of hosts (API 4, right `pane.badge`; `None`: the old ones stay,
    /// empty: none): see [`Response::pane_badges`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane_badges: Option<Vec<extend::Badge>>,
    /// The card for a `hover` call (API 4): see [`Response::card`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<extend::Card>,
    /// Its entries in the header bar (API 4, right `status.bar`; `None`: the old ones stay,
    /// empty: none): see [`Response::status_bar`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_bar: Option<Vec<extend::StatusEntry>>,
    /// The answer to an `enrich` call (API 6): see [`Response::enrich`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enrich: Option<Vec<enrich::Enrichment>>,
}

/// A timer of the plugin (API 3): every `every_secs` seconds Patina calls the plugin with a
/// `timer` call and this name; 0 stops the timer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Timer {
    /// `[a-z0-9-]`, at most 40 characters.
    pub name: String,
    /// At least [`MIN_TIMER_SECS`] and the manifest's `timer_min_interval`; 0 stops it.
    pub every_secs: u32,
}

impl Response {
    /// Nothing to do.
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn hosts(hosts: Vec<Host>) -> Self {
        Self {
            hosts: Some(hosts),
            ..Self::default()
        }
    }

    pub fn snippets(snippets: Vec<Snippet>) -> Self {
        Self {
            snippets: Some(snippets),
            ..Self::default()
        }
    }

    /// Rules the user may accept (answer to the `rules` call).
    pub fn rules(rules: Vec<RuleSuggestion>) -> Self {
        Self {
            rules: Some(rules),
            ..Self::default()
        }
    }

    pub fn actions(actions: Vec<Action>) -> Self {
        Self {
            actions,
            ..Self::default()
        }
    }

    /// One status hint.
    pub fn status(text: &str, secs: u32) -> Self {
        Self::actions(vec![Action::Status {
            text: text.to_owned(),
            secs,
        }])
    }

    pub fn error(message: &str) -> Self {
        Self {
            error: Some(message.to_owned()),
            ..Self::default()
        }
    }

    /// Asks Patina for `requests` (API 2); the `fetched` call brings the responses and `state`.
    pub fn fetch(requests: Vec<Fetch>, state: Option<&str>) -> Self {
        Self {
            fetch: requests,
            state: state.map(str::to_owned),
            ..Self::default()
        }
    }

    /// One notice (API 3).
    pub fn notice(notice: display::Notice) -> Self {
        Self::actions(vec![Action::Notice(notice)])
    }

    /// Sets the header element, or takes it away with `None` (API 3).
    pub fn header(header: Option<display::Header>) -> Self {
        Self::actions(vec![Action::Header(header)])
    }

    /// The badges for the panes of hosts (API 4, right `pane.badge`), replacing the ones named
    /// before; an empty list takes them away.
    pub fn pane_badges(mut self, badges: Vec<extend::Badge>) -> Self {
        self.pane_badges = Some(badges);
        self
    }

    /// The answer to an `enrich` call (API 6, right `ioc.enrich`): at most one entry per value
    /// of the call (at most [`MAX_ENRICH_VALUES`]).
    pub fn enrich(list: Vec<enrich::Enrichment>) -> Self {
        Self {
            enrich: Some(list),
            ..Self::default()
        }
    }

    /// The card for a `hover` call (API 4, right `hover.host`).
    pub fn card(card: extend::Card) -> Self {
        Self {
            card: Some(card),
            ..Self::default()
        }
    }

    /// Its entries in Patina's header bar (API 4, right `status.bar`; at most
    /// [`extend::MAX_STATUS`]), replacing the ones before; an empty list takes them away.
    pub fn status_bar(mut self, entries: Vec<extend::StatusEntry>) -> Self {
        self.status_bar = Some(entries);
        self
    }

    /// Also starts or changes the timer `name` (API 3): a `timer` call every `every_secs`
    /// seconds; 0 stops it. The same interval again keeps the timer's schedule.
    pub fn timer(mut self, name: &str, every_secs: u32) -> Self {
        self.timers.push(Timer {
            name: name.to_owned(),
            every_secs,
        });
        self
    }

    /// What a sidebar shows (answer to a `panel` call, API 3); add actions with
    /// [`Response::with_actions`].
    pub fn panel(elements: Vec<panel::Element>) -> Self {
        Self {
            panel: Some(elements),
            ..Self::default()
        }
    }

    /// What a sidebar shows as a layout tree (answer to a `panel` call, API 5); add actions
    /// with [`Response::with_actions`].
    pub fn layout(root: layout::Node) -> Self {
        Self {
            layout: Some(root),
            ..Self::default()
        }
    }

    /// Changes to the layout tree the sidebar shows (answer to a `panel` call, API 5): replaced
    /// nodes and list items added, changed, removed or reordered, applied in order (at most
    /// 1,000). If one fails, Patina refuses the whole answer and the tree stays as it was; an
    /// update without a tree shown is refused too, so answer `open` with
    /// [`Response::layout`].
    pub fn update(ops: Vec<layout::Update>) -> Self {
        Self {
            update: Some(ops),
            ..Self::default()
        }
    }

    /// The same answer with `actions` as well (after the ones it has).
    pub fn with_actions(mut self, actions: Vec<Action>) -> Self {
        self.actions.extend(actions);
        self
    }

    /// Publishes `data` in the plugin's channel `channel` (API 2).
    pub fn publish(channel: &str, data: serde_json::Value) -> Self {
        Self::actions(vec![Action::Publish {
            channel: channel.to_owned(),
            data,
        }])
    }
}

/// `text` made fit to be typed: line breaks as `\n`, tabs kept, every other control character
/// and the characters that reorder or hide text left out, cut to [`MAX_SEND`] bytes at a
/// character boundary. `None` when nothing is left. Patina refuses a send action with any of
/// these characters, so a plugin cleans its text first.
pub fn sendable(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len().min(MAX_SEND));
    for c in text.replace("\r\n", "\n").chars() {
        let c = if c == '\r' { '\n' } else { c };
        let allowed = c == '\n' || c == '\t' || !(c.is_control() || hidden(c));
        if !allowed {
            continue;
        }
        if out.len() + c.len_utf8() > MAX_SEND {
            break;
        }
        out.push(c);
    }
    (!out.trim().is_empty()).then_some(out)
}

/// Runs `handler` on the request JSON `input` and returns the answer JSON. A request that cannot
/// be read gets an error answer; an answer that would be too large becomes one, too.
pub fn handle(input: &[u8], handler: fn(&Request) -> Response) -> Vec<u8> {
    let mut limit = MAX_OUTPUT;
    let response = match serde_json::from_slice::<Request>(input) {
        Ok(request) if (1..=API).contains(&request.api) => {
            if request.api >= 3 {
                limit = MAX_OUTPUT_V3;
            }
            handler(&request)
        }
        Ok(_) => Response::error("this plugin needs another version of Patina"),
        Err(_) => Response::error("the request could not be read"),
    };
    let out = serde_json::to_vec(&response).unwrap_or_default();
    if out.len() > limit {
        return serde_json::to_vec(&Response::error("the answer is too large")).unwrap_or_default();
    }
    out
}

/// The memory glue behind [`patina_plugin!`]. Each call gets a fresh instance of the module, so
/// memory handed out here is never freed: it goes with the instance.
#[doc(hidden)]
pub mod abi {
    /// Memory for the request: `len` bytes, or 0 when that is not possible.
    pub fn alloc(len: i32) -> i32 {
        let Ok(len) = usize::try_from(len) else {
            return 0;
        };
        let buffer = vec![0u8; len.max(1)].leak();
        i32::try_from(buffer.as_mut_ptr() as usize).unwrap_or(0)
    }

    /// Reads the request Patina wrote at `ptr`, runs `handler` and returns where the answer lies:
    /// its address in the upper 32 bits, its length in the lower 32.
    ///
    /// # Safety
    ///
    /// `ptr` and `len` must describe memory handed out by [`alloc`] and written by the host,
    /// which is what Patina does.
    pub unsafe fn call(ptr: i32, len: i32, handler: fn(&super::Request) -> super::Response) -> i64 {
        let (Ok(ptr), Ok(len)) = (usize::try_from(ptr), usize::try_from(len)) else {
            return 0;
        };
        // SAFETY: the caller promises `len` initialised bytes at `ptr` (see above).
        let input = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
        let output = super::handle(input, handler).leak();
        let (Ok(address), Ok(size)) = (
            u32::try_from(output.as_ptr() as usize),
            u32::try_from(output.len()),
        ) else {
            return 0;
        };
        ((u64::from(address) << 32) | u64::from(size)) as i64
    }
}

/// Exports the two functions Patina calls, `patina_alloc` and `patina_call`, for the handler
/// `fn(&Request) -> Response`. Only on WebAssembly: native builds (tests) leave them out.
#[macro_export]
macro_rules! patina_plugin {
    ($handler:path) => {
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn patina_alloc(len: i32) -> i32 {
            $crate::abi::alloc(len)
        }

        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn patina_call(ptr: i32, len: i32) -> i64 {
            // SAFETY: Patina passes the memory it got from `patina_alloc`, filled with the request.
            unsafe { $crate::abi::call(ptr, len, $handler) }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn echo_command(request: &Request) -> Response {
        match request.call() {
            Call::Command(id) => Response::status(id, 5),
            Call::Hosts => Response::hosts(vec![Host::new("web1").user("ops")]),
            Call::Snippets => Response::snippets(vec![Snippet {
                name: "Uptime".into(),
                text: "uptime".into(),
                ..Snippet::default()
            }]),
            Call::Refresh => Response::fetch(
                vec![Fetch::get("a", "https://alarms.example.com/v1")
                    .secret()
                    .header("accept", "application/json")],
                Some("s1"),
            ),
            Call::Fetched(origin) => {
                let ok = request.response("a").is_some_and(FetchResponse::ok);
                Response::publish("seen", serde_json::json!({"for": origin, "ok": ok}))
            }
            Call::RuleEvent(event) => Response::status(&event.rule, 5),
            Call::Rules => Response::rules(vec![RuleSuggestion::on_command_end(
                "failed", "Failed", "!=0",
            )
            .mark("block")]),
            Call::Start => Response::empty().timer("poll", 30),
            Call::Timer(name) => Response::status(name, 5).timer(name, 0),
            Call::Panel(id) => match request.panel_event() {
                Some(panel::PanelEvent::Click { id: button, .. }) => Response::empty()
                    .with_actions(vec![Action::Input {
                        text: format!("echo {id} {button}"),
                    }]),
                _ => Response::panel(vec![panel::Element::title(id)]),
            },
            Call::Menu(id) => Response::status(id, 5),
            Call::Hover(host) => Response::card(extend::Card::new(host).line("2 alarms")),
            Call::CardAction { action, .. } => {
                Response::empty().with_actions(vec![Action::OpenPanel {
                    id: action.to_owned(),
                }])
            }
            Call::Enrich(iocs) => Response::enrich(
                iocs.iter()
                    .map(|ioc| enrich::Enrichment::new(&ioc.value))
                    .collect(),
            ),
            Call::Status | Call::File(_) | Call::Other => Response::empty(),
        }
    }

    #[test]
    fn enrich_calls_and_answers_of_api_six() {
        let ask: Request = serde_json::from_str(
            r#"{"api":6,"call":"enrich","iocs":[{"type":"ipv4","value":"192.0.2.1"},{"type":"domain","value":"evil.example.com"}],"lang":"en"}"#,
        )
        .unwrap();
        let Call::Enrich(iocs) = ask.call() else {
            panic!("{:?}", ask.call());
        };
        assert_eq!(iocs.len(), 2);
        assert_eq!(
            (iocs[0].kind.as_str(), iocs[0].value.as_str()),
            ("ipv4", "192.0.2.1")
        );
        let answer = Response::enrich(vec![
            enrich::Enrichment::new("192.0.2.1")
                .verdict(enrich::Verdict::Malicious)
                .text("Seen in 12 reports")
                .link("https://intel.example.com/ip/192.0.2.1"),
            enrich::Enrichment::new("evil.example.com"),
        ]);
        assert_eq!(
            serde_json::to_value(answer).unwrap(),
            serde_json::json!({"enrich": [
                {"value": "192.0.2.1", "verdict": "malicious", "text": "Seen in 12 reports",
                 "link": "https://intel.example.com/ip/192.0.2.1"},
                {"value": "evil.example.com"}
            ]})
        );
        assert_eq!(
            serde_json::to_value(echo_command(&ask)).unwrap()["enrich"][1]["value"],
            "evil.example.com"
        );
    }

    #[test]
    fn card_actions_and_the_settings_footer_of_api_five() {
        let click: Request = serde_json::from_str(
            r#"{"api":5,"call":"card_action","action":"alarms","card":{"host":"web01"},"lang":"en"}"#,
        )
        .unwrap();
        assert_eq!(
            click.call(),
            Call::CardAction {
                action: "alarms",
                host: "web01"
            }
        );
        assert_eq!(
            serde_json::to_value(echo_command(&click)).unwrap(),
            serde_json::json!({"actions": [{"open_panel": {"id": "alarms"}}]})
        );
        let footer = Response::empty().with_actions(vec![
            Action::SettingsFooter(Some(
                display::Footer::new("last fetch 12:00").color(panel::Color::Success),
            )),
            Action::SettingsFooter(None),
            Action::RefreshPanel {
                id: "alarms".into(),
            },
        ]);
        assert_eq!(
            serde_json::to_value(footer).unwrap(),
            serde_json::json!({"actions": [
                {"settings_footer": {"text": "last fetch 12:00", "color": "success"}},
                {"settings_footer": null},
                {"refresh_panel": {"id": "alarms"}}
            ]})
        );
        let header = (0..10).fold(
            display::Header::new("", display::Tone::Info),
            |header, n| header.counter_v5(n, panel::Color::Orange),
        );
        assert_eq!(header.counters.len(), display::MAX_COUNTERS_V5);
    }

    #[test]
    fn menu_and_hover_calls_of_api_four() {
        let menu: Request = serde_json::from_str(
            r#"{"api":4,"call":"menu","menu":"look-up","on":"selection","live":false,"selection":"err 42","lang":"en"}"#,
        )
        .unwrap();
        assert_eq!(menu.call(), Call::Menu("look-up"));
        assert_eq!(
            (menu.on.as_deref(), menu.selection()),
            (Some("selection"), Some("err 42"))
        );
        let hover: Request =
            serde_json::from_str(r#"{"api":4,"call":"hover","host":"web01","lang":"en"}"#).unwrap();
        assert_eq!(hover.call(), Call::Hover("web01"));
        let card = serde_json::to_value(echo_command(&hover)).unwrap();
        assert_eq!(
            card,
            serde_json::json!({"card": {"title": "web01", "lines": ["2 alarms"], "level": "info"}})
        );
        let badges = Response::empty().pane_badges(vec![extend::Badge::new(
            "web01",
            "2 alarms",
            display::Tone::Warning,
        )]);
        assert_eq!(
            serde_json::to_value(badges).unwrap(),
            serde_json::json!({"pane_badges": [{"host": "web01", "text": "2 alarms", "level": "warning"}]})
        );
        let bar = Response::empty().status_bar(vec![
            extend::StatusEntry::new("3 open", display::Tone::Warning).tip("Open alarms"),
            extend::StatusEntry::new("ok", display::Tone::Ok),
        ]);
        assert_eq!(
            serde_json::to_value(bar).unwrap(),
            serde_json::json!({"status_bar": [
                {"text": "3 open", "level": "warning", "tip": "Open alarms"},
                {"text": "ok", "level": "ok"}
            ]})
        );
        let host: Request = serde_json::from_str(
            r#"{"api":4,"call":"menu","menu":"ping","on":"host","live":true,"host":"web01","lang":"en"}"#,
        )
        .unwrap();
        assert_eq!(host.call(), Call::Menu("ping"));
        assert_eq!(
            (host.on.as_deref(), host.host.as_deref(), host.live),
            (Some("host"), Some("web01"), Some(true))
        );
        let mut long = extend::Card::new("web01");
        for _ in 0..=extend::MAX_CARD_LINES {
            long = long.line("x");
        }
        assert_eq!(long.lines.len(), extend::MAX_CARD_LINES);
    }

    #[test]
    fn header_counters_and_publish_of_api_four() {
        let mut header = display::Header::new("", display::Tone::Error)
            .counter(2, panel::Color::Danger)
            .counter(1, panel::Color::Orange);
        assert_eq!(
            serde_json::to_value(Response::header(Some(header.clone()))).unwrap(),
            serde_json::json!({"actions": [{"header": {"text": "", "level": "error",
                "counters": [{"count": 2, "color": "danger"}, {"count": 1, "color": "orange"}]}}]})
        );
        for count in 0..10 {
            header = header.counter(count, panel::Color::Default);
        }
        assert_eq!(header.counters.len(), display::MAX_COUNTERS);
        let publish = Response::panel(Vec::new()).with_actions(vec![Action::Publish {
            channel: "alerts".into(),
            data: serde_json::json!({"open": 3}),
        }]);
        assert_eq!(
            serde_json::to_value(publish).unwrap(),
            serde_json::json!({"panel": [], "actions": [{"publish": {"channel": "alerts", "data": {"open": 3}}}]})
        );
    }

    #[test]
    fn timer_calls_and_the_clock_of_api_three() {
        let request: Request = serde_json::from_str(
            r#"{"api":3,"call":"timer","timer":"poll","lang":"en","now_ms":1700000000123,
                "tz":{"name":"Europe/Berlin","offset_secs":3600}}"#,
        )
        .unwrap();
        assert_eq!(request.call(), Call::Timer("poll"));
        assert_eq!(request.now_ms, Some(1_700_000_000_123));
        let tz = request.tz.clone().unwrap();
        assert_eq!(
            (tz.name.as_deref(), tz.offset_secs),
            (Some("Europe/Berlin"), 3600)
        );
        assert_eq!(
            serde_json::to_value(echo_command(&request)).unwrap(),
            serde_json::json!({"actions":[{"status":{"text":"poll","secs":5}}],
                "timers":[{"name":"poll","every_secs":0}]})
        );
        let start: Request =
            serde_json::from_str(r#"{"api":3,"call":"start","lang":"en"}"#).unwrap();
        assert_eq!(start.call(), Call::Start);
        assert_eq!(start.tz, None);
        assert_eq!(
            serde_json::to_value(echo_command(&start)).unwrap(),
            serde_json::json!({"timers":[{"name":"poll","every_secs":30}]})
        );
    }

    fn run(request: &str) -> serde_json::Value {
        serde_json::from_slice(&handle(request.as_bytes(), echo_command)).unwrap()
    }

    #[test]
    fn panel_calls_read_their_sidebar_and_event() {
        assert_eq!(
            run(r#"{"api":2,"call":"panel","panel":"list","event":{"event":"open"},"lang":"en"}"#),
            serde_json::json!({"panel":[{"type":"text","text":"list","style":"title"}]})
        );
        assert_eq!(
            run(
                r#"{"api":2,"call":"panel","panel":"list","event":{"event":"click","id":"b"},"lang":"en"}"#
            ),
            serde_json::json!({"actions":[{"input":{"text":"echo list b"}}]})
        );
        let request: Request = serde_json::from_str(
            r#"{"api":2,"call":"panel","panel":"f","event":{"event":"form_submit","form":"f","values":{"a":1}}}"#,
        )
        .unwrap();
        assert_eq!(request.panel_event(), Some(panel::PanelEvent::Other));
        assert!(request.form_event().unwrap().submitted());
        let host = Action::OpenHost {
            name: "db-1".into(),
            user: Some("ops".into()),
            connect: None,
            target: None,
            live: false,
        };
        assert_eq!(
            serde_json::to_value(vec![host, Action::OpenPanel { id: "x".into() }]).unwrap(),
            serde_json::json!([{"open_host":{"name":"db-1","user":"ops"}},{"open_panel":{"id":"x"}}])
        );
    }

    #[test]
    fn requests_and_answers_have_the_shape_patina_expects() {
        assert_eq!(
            run(r#"{"api":1,"call":"command","command":"go","lang":"de"}"#),
            serde_json::json!({"actions":[{"status":{"text":"go","secs":5}}]})
        );
        assert_eq!(
            run(r#"{"api":1,"call":"hosts","lang":"en"}"#),
            serde_json::json!({"hosts":[{"name":"web1","user":"ops"}]})
        );
        assert_eq!(
            run(r#"{"api":1,"call":"snippets","lang":"en"}"#),
            serde_json::json!({"snippets":[{"name":"Uptime","text":"uptime"}]})
        );
        assert_eq!(
            run(r#"{"api":2,"call":"rules","lang":"en"}"#),
            serde_json::json!({"rules":[{"id":"failed","name":"Failed","trigger":"command_end",
                "exit":"!=0","action":"mark","mark":"block"}]})
        );
        assert_eq!(
            run(r#"{"api":1,"call":"something-new","lang":"en"}"#),
            serde_json::json!({})
        );
        let send = Response::actions(vec![Action::Send {
            to: Target::Next,
            text: "ls".into(),
            enter: false,
        }]);
        assert_eq!(
            serde_json::to_value(&send).unwrap(),
            serde_json::json!({"actions":[{"send":{"to":"next","text":"ls"}}]})
        );
    }

    #[test]
    fn api_three_answers_show_notices_header_elements_and_notifications() {
        use display::{Click, Desktop, Header, Level, Notice, Tone};
        let answer = Response::actions(vec![
            Action::Notice(
                Notice::new("3 new alarms", Level::Warning)
                    .secs(10)
                    .command("Show", "show"),
            ),
            Action::Header(Some(
                Header::new("3 alarms", Tone::Error)
                    .icon("bell")
                    .tip("Open alarms")
                    .click(Click::Panel("alarms".into())),
            )),
            Action::Notify(Desktop {
                title: "Alarm".into(),
                body: String::new(),
            }),
        ]);
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            serde_json::json!({"actions":[
                {"notice":{"text":"3 new alarms","level":"warning","secs":10,
                    "action":{"label":"Show","command":"show"}}},
                {"header":{"text":"3 alarms","icon":"bell","level":"error","tip":"Open alarms",
                    "click":{"panel":"alarms"}}},
                {"notify":{"title":"Alarm"}}
            ]})
        );
        assert_eq!(
            serde_json::to_value(Response::header(None)).unwrap(),
            serde_json::json!({"actions":[{"header":null}]})
        );
        assert_eq!(
            serde_json::to_value(Response::notice(Notice::new("x", Level::Info))).unwrap(),
            serde_json::json!({"actions":[{"notice":{"text":"x","level":"info"}}]})
        );
    }

    #[test]
    fn api_two_brings_requests_responses_and_channels() {
        assert_eq!(
            run(r#"{"api":2,"call":"refresh","lang":"en"}"#),
            serde_json::json!({"fetch":[{"id":"a","method":"GET","url":"https://alarms.example.com/v1",
                "headers":{"accept":"application/json"},"secret":true}],"state":"s1"})
        );
        assert_eq!(
            run(
                r#"{"api":2,"call":"fetched","for":"refresh","lang":"en","state":"s1",
                "responses":[{"id":"a","status":200,"type":"application/json","body":"{}"}]}"#
            ),
            serde_json::json!({"actions":[{"publish":{"channel":"seen","data":{"for":"refresh","ok":true}}}]})
        );
        let request: Request = serde_json::from_str(
            r#"{"api":2,"call":"fetched","for":"command","command":"go","lang":"en",
                "responses":[{"id":"a","status":401,"body":"{\"n\":1}"},{"id":"b","error":"timeout"}],
                "channels":{"feed.alarms":{"data":{"count":2},"updated":1766500000}}}"#,
        )
        .unwrap();
        assert_eq!(request.call(), Call::Fetched("command"));
        let a = request.response("a").unwrap();
        assert!(!a.ok());
        assert_eq!(a.json::<serde_json::Value>().unwrap()["n"], 1);
        assert_eq!(
            request.response("b").unwrap().error.as_deref(),
            Some("timeout")
        );
        assert_eq!(
            request.response("b").unwrap().json::<serde_json::Value>(),
            None
        );
        assert!(request.response("c").is_none());
        assert_eq!(request.channel("feed.alarms").unwrap()["count"], 2);
        assert_eq!(request.channels["feed.alarms"].updated, 1_766_500_000);
        assert_eq!(request.channel("other.data"), None);
        let post = Fetch::post("p", "https://x.test:8443/q", "{}");
        assert_eq!(
            serde_json::to_value(Response::fetch(vec![post], None)).unwrap(),
            serde_json::json!({"fetch":[{"id":"p","method":"POST","url":"https://x.test:8443/q","body":"{}"}]})
        );
    }

    #[test]
    fn settings_fields_are_read_and_a_request_names_the_token_of_one() {
        let request: Request = serde_json::from_str(
            r#"{"api":2,"call":"refresh","lang":"en","settings":{"path":"/api/v1/alarms",
                "min-count":2,"show-zero":true,"severity":"major","hosts":["db-1","cam-7"]}}"#,
        )
        .unwrap();
        assert_eq!(request.setting_text("path"), Some("/api/v1/alarms"));
        assert_eq!(request.setting_text("severity"), Some("major"));
        assert_eq!(request.setting_number("min-count"), Some(2));
        assert_eq!(request.setting_switch("show-zero"), Some(true));
        assert_eq!(request.setting_list("hosts"), ["db-1", "cam-7"]);
        // Another kind, or no such field: nothing.
        assert_eq!(request.setting_text("min-count"), None);
        assert_eq!(request.setting_number("missing"), None);
        assert!(request.setting_list("path").is_empty());
        // A request of an older Patina has none.
        let old: Request = serde_json::from_str(r#"{"api":2,"call":"status"}"#).unwrap();
        assert!(old.settings.is_empty());
        let fetch = Fetch::get("t", "https://tickets.example.com/x").secret_named("ticket-token");
        assert_eq!(
            serde_json::to_value(&fetch).unwrap(),
            serde_json::json!({"id":"t","method":"GET","url":"https://tickets.example.com/x",
                "secret":"ticket-token"})
        );
        assert_eq!(
            serde_json::to_value(Fetch::get("t", "https://a.test/").secret()).unwrap()["secret"],
            true
        );
        // API 3: the request's own timeouts.
        assert_eq!(
            serde_json::to_value(
                Fetch::get("t", "https://a.test/")
                    .timeout(120)
                    .connect_timeout(5)
            )
            .unwrap(),
            serde_json::json!({"id":"t","method":"GET","url":"https://a.test/","timeout":120,
                "connect_timeout":5})
        );
    }

    #[test]
    fn rule_events_come_with_what_the_plugin_may_see() {
        let request: Request = serde_json::from_str(
            r#"{"api":2,"call":"rule_event","lang":"en",
                "rule_event":{"rule":"disk","trigger":"output","host":"web-01","live":false,
                              "exit":1,"command":"df -h","values":{"g1":"/var"}}}"#,
        )
        .unwrap();
        let Call::RuleEvent(event) = request.call() else {
            panic!("a rule event");
        };
        assert_eq!((event.rule.as_str(), event.exit), ("disk", Some(1)));
        assert_eq!(event.values["g1"], "/var");
        assert_eq!(event.channel, None);
        assert_eq!(
            run(
                r#"{"api":2,"call":"rule_event","lang":"en","rule_event":{"rule":"r","trigger":"channel","live":false,"channel":"a.b","data":{"x":1}}}"#
            ),
            serde_json::json!({"actions":[{"status":{"text":"r","secs":5}}]})
        );
        // Without its event the call is one this crate does not know.
        assert_eq!(
            run(r#"{"api":2,"call":"rule_event","lang":"en"}"#),
            serde_json::json!({})
        );
    }

    #[test]
    fn hosts_carry_a_subtitle_and_a_badge_only_when_set() {
        let plain = serde_json::to_value(Host::new("web1")).unwrap();
        assert_eq!(plain, serde_json::json!({"name": "web1"}));
        let alarm = Host::new("cam-7")
            .subtitle("3 open alarms · last 10:42")
            .severity(Severity::Critical, Some("2 crit"));
        assert_eq!(
            serde_json::to_value(alarm).unwrap(),
            serde_json::json!({"name": "cam-7", "subtitle": "3 open alarms · last 10:42",
                "severity": "critical", "badge": "2 crit"})
        );
        let bare = Host::new("db").severity(Severity::Info, None);
        assert_eq!(
            serde_json::to_value(bare).unwrap(),
            serde_json::json!({"name": "db", "severity": "info"})
        );
    }

    #[test]
    fn the_git_repository_of_the_pane_is_read() {
        let request: Request = serde_json::from_str(
            r#"{"api":2,"call":"status","lang":"en","git":{"branch":"feature/x",
                "upstream":"feature/y","remote":{"host":"github.com","path":"owner/repo"}}}"#,
        )
        .unwrap();
        let git = request.git.as_ref().unwrap();
        assert_eq!(git.branch.as_deref(), Some("feature/x"));
        assert_eq!(git.remote_branch(), Some("feature/y"));
        assert_eq!(
            git.remote,
            Some(GitRemote {
                host: "github.com".into(),
                path: "owner/repo".into()
            })
        );
        // A detached HEAD without upstream and remote.
        let detached: PaneGit = serde_json::from_str("{}").unwrap();
        assert_eq!(detached, PaneGit::default());
        assert_eq!(detached.remote_branch(), None);
        let branch_only: PaneGit = serde_json::from_str(r#"{"branch":"main"}"#).unwrap();
        assert_eq!(branch_only.remote_branch(), Some("main"));
        // Without the right (or an older Patina): nothing.
        let old: Request = serde_json::from_str(r#"{"api":2,"call":"status"}"#).unwrap();
        assert_eq!(old.git, None);
    }

    #[test]
    fn unreadable_requests_get_an_error_answer() {
        assert!(run("not json")["error"].is_string());
        assert!(run(r#"{"api":7,"call":"hosts"}"#)["error"].is_string());
        assert!(run(r#"{"api":6,"call":"hosts"}"#)["hosts"].is_array());
        assert!(run(r#"{"api":5,"call":"hosts"}"#)["hosts"].is_array());
        assert!(run(r#"{"api":3,"call":"hosts"}"#)["hosts"].is_array());
        assert!(run(r#"{"api":0,"call":"hosts"}"#)["error"].is_string());
        assert!(run(r#"{"api":2,"call":"hosts"}"#)["hosts"].is_array());
    }

    #[test]
    fn the_screen_fields_are_read() {
        let request: Request = serde_json::from_str(
            r#"{"api":1,"call":"command","command":"x","lang":"en",
                "pane":{"live":true,"host":"db1"},"screen":"$ ls","selection":"  "}"#,
        )
        .unwrap();
        assert_eq!(request.call(), Call::Command("x"));
        assert!(request.pane.as_ref().unwrap().live);
        assert_eq!(request.selection(), None, "white space only");
        assert!(!request.german());
    }

    #[test]
    fn text_is_made_sendable() {
        assert_eq!(sendable("ls -l\r\npwd\r").as_deref(), Some("ls -l\npwd\n"));
        assert_eq!(
            sendable("a\u{1b}[31mb\u{7}\tc\u{202E}d").as_deref(),
            Some("a[31mb\tcd")
        );
        assert_eq!(sendable("\u{1b}\u{7}  "), None);
        // Every character Patina refuses goes, also the rarer ones.
        assert_eq!(
            sendable("a\u{61C}b\u{180E}c\u{206A}d\u{2065}e").as_deref(),
            Some("abcde")
        );
        let long = "ä".repeat(MAX_SEND);
        let cut = sendable(&long).unwrap();
        assert!(cut.len() <= MAX_SEND && cut.chars().all(|c| c == 'ä'));
    }
}
