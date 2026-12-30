// SPDX-License-Identifier: GPL-3.0-or-later
//! What Patina sends a plugin and what it accepts back (JSON, API versions 1 and 2).
//!
//! Requests: `{"api":1,"call":"command"|"hosts"|"snippets"|"status","lang":"en"|"de", …}` (`api`
//! is the plugin's own); a command call of a plugin with the right to read the screen also
//! carries `pane`, `screen` and `selection`. API 2 adds the periodic `refresh` call and the fetch
//! exchange: an answer to `command`, `status`, `refresh` or `fetched` may ask for HTTPS requests
//! instead (`{"fetch":[…],"state":…}`, [`parse_fetch`]), which Patina checks and makes, and the
//! plugin gets the responses in a `fetched` call. An API 2 plugin also gets the data channels it
//! may read (`channels`, in every request but `fetched`), and the answer to a `status` or
//! `refresh` call may publish to its own channels. A plugin with settings fields gets their values
//! in every request (`settings`, never a secret field), and a request may carry the token of a
//! secret field (`"secret": "<key>"`).
//!
//! Answers are checked here, before anything reaches the app: hosts must be valid ssh targets,
//! snippets get the same limits as the user's own (and never press Enter), text to send has no
//! control characters except line breaks and tabs, channel data is small, and there are only a
//! few actions per call. An answer with an unknown action, a send from a background call or a
//! publish from a command is refused whole.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::channels::{self, Channels};
use super::display;
use super::net::{self, FetchError, RawRequest, SecretRef};
use crate::hosts::{self, Connect, Host, SourceId};
use crate::i18n::{fill, tr, Lang};
use crate::snippet_scope::Scope;
use crate::snippets::{self, Snippet};

/// The most actions one answer of an API 1 or 2 plugin may hold.
pub const MAX_ACTIONS: usize = 4;
/// The most actions one answer of an API 3 plugin may hold (notices, header, publishes and
/// sends of one answer; sends keep their own rate limit). Only a guard against endless lists.
pub const MAX_ACTIONS_V3: usize = 64;
/// The longest text one send action may type (bytes).
pub const MAX_SEND: usize = 4096;
/// The most hosts one plugin may offer.
pub const MAX_HOSTS: usize = 1000;
/// The most snippets one plugin may offer.
pub const MAX_SNIPPETS: usize = 50;
/// The visible text and the selection handed to a command are cut to this many bytes each.
pub const MAX_SCREEN: usize = 64 << 10;
/// Status hints: shown length, life time in seconds.
pub const MAX_STATUS_CHARS: usize = 80;
pub const STATUS_SECS: std::ops::RangeInclusive<u32> = 1..=300;
const DEFAULT_STATUS_SECS: u32 = 10;
/// The largest answer that is parsed for a plugin of API 1 or 2.
pub const MAX_OUTPUT: usize = 256 << 10;
/// The largest answer of an API 3 plugin (`plugin_rt::MAX_OUTPUT`): side panels with thousands of
/// rows travel in answers. Only a guard against running out of memory.
pub const MAX_OUTPUT_V3: usize = 16 << 20;

/// The largest answer a plugin of manifest API `api` may give.
pub fn max_output(api: u32) -> usize {
    if api >= 3 {
        MAX_OUTPUT_V3
    } else {
        MAX_OUTPUT
    }
}
/// The largest request that is sent (`plugin_rt::MAX_INPUT`): two screen-sized texts, or two
/// response bodies with the state of a fetch exchange.
pub const MAX_INPUT: usize = 256 << 10;
/// The largest request of an API 3 plugin: a `fetched` request with every answer of the round
/// at the largest limit a manifest may ask for, even if escaping doubles it.
pub const MAX_INPUT_V3: usize =
    MAX_INPUT + 2 * net::MAX_FETCHES * ((*net::RESPONSE_MIB.end() as usize) << 20);

/// The values of a plugin's settings fields as its requests carry them (`settings::to_json`).
pub type SettingsJson = serde_json::Map<String, serde_json::Value>;

/// What the active pane shows, for a command of a plugin allowed to read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub screen: String,
    pub selection: Option<String>,
    pub live: bool,
    pub host: Option<String>,
}

/// The calls whose answers may ask for requests (API 2); a `fetched` call continues one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchFor {
    Command,
    Status,
    Refresh,
    /// A timer's call (API 3, `timer.rs`).
    Timer,
    /// The call once after loading (API 3).
    Start,
    /// A sidebar's call (API 3; see `ui.rs`).
    Panel,
    /// An `enrich` call (API 6; see `enrich.rs`).
    Enrich,
}

impl FetchFor {
    pub fn id(self) -> &'static str {
        match self {
            FetchFor::Command => "command",
            FetchFor::Status => "status",
            FetchFor::Refresh => "refresh",
            FetchFor::Timer => "timer",
            FetchFor::Start => "start",
            FetchFor::Panel => "panel",
            FetchFor::Enrich => "enrich",
        }
    }
}

/// What came back for one request of a fetch answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    /// The request's `id`.
    pub id: String,
    pub result: Result<Reply, FetchError>,
}

/// A response from the server, cleaned for the plugin (any status: errors and redirects too).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    /// Visible ASCII, at most `net::MAX_TYPE` bytes; empty when the server sent none.
    pub content_type: String,
    /// The target of a redirect (3xx only), visible ASCII, at most `net::MAX_URL` bytes.
    pub location: Option<String>,
    pub body: String,
}

/// What a plugin with the right `rule.events` gets when one of the user's rules hands it an event.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuleEvent {
    /// The rule's name.
    pub rule: String,
    /// `output`, `command_end`, `connection` or `channel`.
    pub trigger: &'static str,
    /// For a connection: `opened`, `closed` or `failed`.
    pub event: Option<&'static str>,
    pub host: Option<String>,
    pub live: bool,
    pub exit: Option<i32>,
    /// Only with the right `screen.read`: the command line and the pattern's values (cleaned,
    /// short).
    pub command: Option<String>,
    pub values: BTreeMap<String, String>,
    /// Only for a channel the plugin may read: its id and data.
    pub channel: Option<String>,
    pub data: Option<std::sync::Arc<serde_json::Value>>,
}

/// One call into a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    Command {
        id: String,
        context: Option<Context>,
    },
    Hosts,
    Snippets,
    Status,
    /// The periodic call of API 2 (`refresh_interval`): like `status`, it may not type anything.
    Refresh,
    /// The responses to the requests an answer asked for (API 2). `command`: the command's id
    /// when `origin` is a command; `state`: what the plugin asked to get back.
    Fetched {
        origin: FetchFor,
        command: Option<String>,
        state: Option<String>,
        responses: Vec<Response>,
    },
    /// An event of a rule (API 2, right `rule.events`): the answer may only show a hint.
    RuleEvent(Box<RuleEvent>),
    /// The rules the plugin suggests (API 2, right `rule.suggest`), asked for once after loading.
    Rules,
    /// A tick of the plugin's timer `name` (API 3): like `refresh`, it may not type anything.
    Timer {
        name: String,
    },
    /// The call once after loading (API 3), where a plugin starts its timers.
    Start,
    /// What sidebar `panel` shows, after `event` (API 3, right `panel`; the answer is read by
    /// `ui::parse_answer`).
    Panel {
        panel: String,
        event: super::ui::Event,
    },
    /// A context menu entry `id` of kind `on` was clicked (API 4, see `extend.rs`): whether the
    /// pane is live, and only what the kind hands over (the selection for a selection entry,
    /// the host name for a host entry). It makes no requests.
    Menu {
        id: String,
        on: super::extend::On,
        live: bool,
        selection: Option<String>,
        host: Option<String>,
    },
    /// The host name under the pointer (API 4, right `hover.host`): the answer holds the card
    /// (`extend::parse_card`). It makes no requests.
    Hover {
        host: String,
    },
    /// A button `action` of the plugin's card for `host` was clicked (API 5, right
    /// `hover.host`): its answer is a command's the user started (`open_panel`, a send, …).
    /// It makes no requests.
    CardAction {
        action: String,
        host: String,
    },
    /// The indicators of compromise the user ticked in the IOC card and asked this plugin about
    /// (API 6, right `ioc.enrich`): pairs of type (`iocs::Kind::id`) and value. The answer is
    /// read by `enrich::parse_answer`; it may make requests first.
    Enrich {
        iocs: Vec<(&'static str, String)>,
    },
}

/// One value of an `enrich` call (API 6).
#[derive(Serialize)]
struct IocJson<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    value: &'a str,
}

/// What a card was made for, as a `card_action` call names it (API 5).
#[derive(Serialize)]
struct CardJson<'a> {
    host: &'a str,
}

impl Call {
    fn name(&self) -> &'static str {
        match self {
            Call::Command { .. } => "command",
            Call::Hosts => "hosts",
            Call::Snippets => "snippets",
            Call::Status => "status",
            Call::Refresh => "refresh",
            Call::Fetched { .. } => "fetched",
            Call::RuleEvent(_) => "rule_event",
            Call::Rules => "rules",
            Call::Timer { .. } => "timer",
            Call::Start => "start",
            Call::Panel { .. } => "panel",
            Call::Menu { .. } => "menu",
            Call::Hover { .. } => "hover",
            Call::CardAction { .. } => "card_action",
            Call::Enrich { .. } => "enrich",
        }
    }

    /// The calls whose answers may ask for requests (API 2): commands, status and refresh.
    pub fn fetch_origin(&self) -> Option<FetchFor> {
        match self {
            Call::Command { .. } => Some(FetchFor::Command),
            Call::Status => Some(FetchFor::Status),
            Call::Refresh => Some(FetchFor::Refresh),
            Call::Timer { .. } => Some(FetchFor::Timer),
            Call::Start => Some(FetchFor::Start),
            Call::Panel { .. } => Some(FetchFor::Panel),
            Call::Enrich { .. } => Some(FetchFor::Enrich),
            Call::Hosts
            | Call::Snippets
            | Call::Fetched { .. }
            | Call::RuleEvent(_)
            | Call::Rules
            | Call::Menu { .. }
            | Call::Hover { .. }
            | Call::CardAction { .. } => None,
        }
    }

    /// Whether an answer may type into a pane: only a command's (also after its requests), and
    /// the answers to the other calls the user started (a menu entry, a card's button).
    pub fn may_send(&self) -> bool {
        matches!(
            self,
            Call::Command { .. }
                | Call::Menu { .. }
                | Call::CardAction { .. }
                | Call::Fetched {
                    origin: FetchFor::Command,
                    ..
                }
        )
    }

    /// Whether an answer may publish to the plugin's channels: a status or refresh call's (also
    /// after its requests), never a command's (it may be built from what a pane shows).
    pub fn may_publish(&self) -> bool {
        matches!(
            self,
            Call::Status
                | Call::Refresh
                | Call::Timer { .. }
                | Call::Start
                | Call::Fetched {
                    origin: FetchFor::Status
                        | FetchFor::Refresh
                        | FetchFor::Timer
                        | FetchFor::Start,
                    ..
                }
        )
    }
}

#[derive(Serialize)]
struct Request<'a> {
    api: u32,
    call: &'static str,
    lang: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pane: Option<PaneInfo<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    screen: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selection: Option<Option<&'a str>>,
    #[serde(rename = "for", skip_serializing_if = "Option::is_none")]
    origin: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    responses: Option<Vec<ResponseJson<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<BTreeMap<&'a str, ChannelJson<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule_event: Option<RuleEventJson<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    settings: Option<&'a SettingsJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git: Option<&'a PaneGit>,
    /// API 3: the timer of a `timer` call, the time (UTC, ms) and the local time zone.
    #[serde(skip_serializing_if = "Option::is_none")]
    timer: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    now_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tz: Option<super::timezone::Zone>,
    #[serde(skip_serializing_if = "Option::is_none")]
    panel: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event: Option<serde_json::Value>,
    /// API 4: the entry of a `menu` call and its kind, the pane's live mark, and the host name
    /// of a host entry or a `hover` call.
    #[serde(skip_serializing_if = "Option::is_none")]
    menu: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    on: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    live: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<&'a str>,
    /// API 5: the button of a card and what the card was made for (`card_action`).
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    card: Option<CardJson<'a>>,
    /// API 6: the values of an `enrich` call.
    #[serde(skip_serializing_if = "Option::is_none")]
    iocs: Option<Vec<IocJson<'a>>>,
}

/// The Git repository of the focused pane's folder, for a plugin with the right `pane.git` (API
/// 2): the local branch, the upstream's branch name on its remote and that remote's host and
/// path. Never a user, a password or a port of the remote's address (see `git_info.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PaneGit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<GitRemote>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GitRemote {
    pub host: String,
    pub path: String,
}

impl PaneGit {
    pub fn of(info: &crate::git_info::GitInfo) -> Self {
        PaneGit {
            branch: info.branch.clone(),
            upstream: info.upstream.as_ref().and(info.remote_branch.clone()),
            remote: info.remote.as_ref().map(|remote| GitRemote {
                host: remote.host.clone(),
                path: remote.path.clone(),
            }),
        }
    }
}

/// A [`RuleEvent`] as the plugin reads it.
#[derive(Serialize)]
struct RuleEventJson<'a> {
    rule: &'a str,
    trigger: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    event: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<&'a str>,
    live: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<&'a str>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    values: &'a BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<&'a serde_json::Value>,
}

/// A channel as the plugin reads it: its data and when it was published (Unix seconds).
#[derive(Serialize)]
struct ChannelJson<'a> {
    data: &'a serde_json::Value,
    updated: u64,
}

/// A [`Response`] as the plugin reads it: `status`, `type`, `location` (3xx) and `body`, or
/// `error`.
#[derive(Serialize)]
struct ResponseJson<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<u16>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    content_type: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'static str>,
}

impl<'a> ResponseJson<'a> {
    fn of(response: &'a Response) -> Self {
        let mut json = ResponseJson {
            id: &response.id,
            status: None,
            content_type: None,
            location: None,
            body: None,
            error: None,
        };
        match &response.result {
            Ok(reply) => {
                json.status = Some(reply.status);
                json.content_type = Some(&reply.content_type);
                json.location = reply.location.as_deref();
                json.body = Some(&reply.body);
            }
            Err(error) => json.error = Some(error.id()),
        }
        json
    }
}

#[derive(Serialize)]
struct PaneInfo<'a> {
    live: bool,
    host: Option<&'a str>,
}

/// `value` with every known secret value replaced by its placeholder in every string (also
/// the names of objects); how many places. Numbers that spell a value count too.
fn hide_in_json(value: &mut serde_json::Value) -> usize {
    use crate::modules::secrets::vault::mask::{finds, redact_in_place, PLACEHOLDER};
    use serde_json::Value;
    match value {
        Value::String(text) => redact_in_place(text),
        Value::Number(number) => {
            if finds(&number.to_string()).is_empty() {
                0
            } else {
                *value = Value::String(PLACEHOLDER.to_owned());
                1
            }
        }
        Value::Array(items) => items.iter_mut().map(hide_in_json).sum(),
        Value::Object(map) => {
            let mut count = 0;
            let mut hidden = serde_json::Map::new();
            for (key, mut item) in std::mem::take(map) {
                count += hide_in_json(&mut item);
                let mut name = key;
                count += redact_in_place(&mut name);
                // Two names that became one keep the later value (the placeholder says all).
                hidden.insert(name, item);
            }
            *map = hidden;
            count
        }
        Value::Null | Value::Bool(_) => 0,
    }
}

/// `channels` with every known secret value replaced by its placeholder in the data.
pub fn channels_without_secrets(channels: &Channels) -> Channels {
    channels
        .iter()
        .map(|(id, value)| {
            let mut data = (*value.data).clone();
            let hidden = if hide_in_json(&mut data) == 0 {
                value.data.clone()
            } else {
                std::sync::Arc::new(data)
            };
            (
                id.clone(),
                channels::ChannelValue {
                    data: hidden,
                    ..value.clone()
                },
            )
        })
        .collect()
}

/// `call` with every value of the vault, and of the password managers read since, replaced by
/// its placeholder in the texts that come from the user's panes, from channels and from servers
/// (a plugin may be allowed to read the screen, a selection, a rule's text or a response, never
/// a secret that stands in them). Nothing is copied while no value is looked for.
pub fn without_secrets(call: &Call) -> std::borrow::Cow<'_, Call> {
    use crate::modules::secrets::vault::mask::{active, redact_in_place};
    if !active() {
        return std::borrow::Cow::Borrowed(call);
    }
    let mut call = call.clone();
    let hide = |text: &mut String| {
        redact_in_place(text);
    };
    match &mut call {
        Call::Command {
            context: Some(context),
            ..
        } => {
            hide(&mut context.screen);
            context.selection.iter_mut().for_each(hide);
        }
        Call::Menu { selection, .. } => selection.iter_mut().for_each(hide),
        Call::RuleEvent(event) => {
            event.command.iter_mut().for_each(hide);
            event.values.values_mut().for_each(hide);
            if let Some(data) = &mut event.data {
                let mut changed = (**data).clone();
                if hide_in_json(&mut changed) > 0 {
                    *data = std::sync::Arc::new(changed);
                }
            }
        }
        Call::Enrich { iocs } => iocs.iter_mut().for_each(|(_, value)| hide(value)),
        Call::Fetched { responses, .. } => {
            for response in responses {
                if let Ok(reply) = &mut response.result {
                    hide(&mut reply.body);
                    hide(&mut reply.content_type);
                    reply.location.iter_mut().for_each(hide);
                }
            }
        }
        _ => {}
    }
    std::borrow::Cow::Owned(call)
}

/// The request for `call` to a plugin of manifest API `api`, as JSON.
#[cfg(test)]
pub fn request_json(call: &Call, api: u32, lang: Lang) -> Vec<u8> {
    request_json_with(call, api, lang, &Channels::new())
}

/// [`request_json`] with the data `channels` the plugin may read (only API 2 plugins get them,
/// and never in a `fetched` call).
#[cfg(test)]
pub fn request_json_with(call: &Call, api: u32, lang: Lang, channels: &Channels) -> Vec<u8> {
    request_json_git(call, api, lang, channels, None, None)
}

/// The request for `call` to a plugin of manifest API `api`, as JSON, with the data `channels`
/// the plugin may read (only API 2 plugins get them, and never in a `fetched` call), the values
/// of the plugin's settings fields (API 2 only, in every request; left out when there are none)
/// and the focused pane's Git repository for a plugin with `pane.git` (only API 2 plugins get it,
/// and only in `command`, `status` and `refresh` calls).
pub fn request_json_git(
    call: &Call,
    api: u32,
    lang: Lang,
    channels: &Channels,
    settings: Option<&SettingsJson>,
    git: Option<&PaneGit>,
) -> Vec<u8> {
    // Every request of every call goes through here: no value of the vault or of a password
    // manager leaves in a text taken from a pane, a channel or a server's response.
    let call = without_secrets(call);
    let call: &Call = &call;
    let hidden;
    let channels = if crate::modules::secrets::vault::mask::active() {
        hidden = channels_without_secrets(channels);
        &hidden
    } else {
        channels
    };
    let (command, context) = match call {
        Call::Command { id, context } => (Some(id.as_str()), context.as_ref()),
        // A sidebar's exchange carries the sidebar's id where a command's carries its own.
        Call::Fetched {
            origin: FetchFor::Panel,
            ..
        } => (None, None),
        Call::Fetched { command, .. } => (command.as_deref(), None),
        _ => (None, None),
    };
    let (panel, event) = match call {
        Call::Panel { panel, event } => (Some(panel.as_str()), Some(event.to_json())),
        Call::Fetched {
            origin: FetchFor::Panel,
            command,
            ..
        } => (command.as_deref(), None),
        _ => (None, None),
    };
    let (origin, state, responses) = match call {
        Call::Fetched {
            origin,
            state,
            responses,
            ..
        } => (
            Some(origin.id()),
            state.as_deref(),
            Some(responses.iter().map(ResponseJson::of).collect()),
        ),
        _ => (None, None, None),
    };
    let request = Request {
        api,
        call: call.name(),
        lang: match lang {
            Lang::De => "de",
            Lang::En => "en",
        },
        command,
        pane: context.map(|context| PaneInfo {
            live: context.live,
            host: context.host.as_deref(),
        }),
        screen: context.map(|context| crate::cleantext::cut_bytes(&context.screen, MAX_SCREEN)),
        selection: match call {
            Call::Menu {
                selection: Some(text),
                ..
            } => Some(Some(crate::cleantext::cut_bytes(text, MAX_SCREEN))),
            _ => context.map(|context| {
                context
                    .selection
                    .as_deref()
                    .map(|text| crate::cleantext::cut_bytes(text, MAX_SCREEN))
            }),
        },
        origin,
        state,
        responses,
        channels: (api >= 2 && !channels.is_empty() && !matches!(call, Call::Fetched { .. })).then(
            || {
                channels
                    .iter()
                    .map(|(id, value)| {
                        (
                            id.as_str(),
                            ChannelJson {
                                data: value.data.as_ref(),
                                updated: value.updated,
                            },
                        )
                    })
                    .collect()
            },
        ),
        rule_event: match call {
            Call::RuleEvent(event) => Some(RuleEventJson {
                rule: &event.rule,
                trigger: event.trigger,
                event: event.event,
                host: event.host.as_deref(),
                live: event.live,
                exit: event.exit,
                command: event.command.as_deref(),
                values: &event.values,
                channel: event.channel.as_deref(),
                data: event.data.as_deref(),
            }),
            _ => None,
        },
        settings: settings.filter(|values| api >= 2 && !values.is_empty()),
        git: git.filter(|_| {
            api >= 2 && matches!(call, Call::Command { .. } | Call::Status | Call::Refresh)
        }),
        timer: match call {
            Call::Timer { name } => Some(name),
            _ => None,
        },
        now_ms: (api >= 3).then(crate::clock::now_millis),
        tz: (api >= 3).then(|| super::timezone::zone(crate::clock::now_secs())),
        panel: panel.filter(|_| api >= 3),
        event: event.filter(|_| api >= 3),
        menu: match call {
            Call::Menu { id, .. } => Some(id),
            _ => None,
        },
        on: match call {
            Call::Menu { on, .. } => Some(on.id()),
            _ => None,
        },
        live: match call {
            Call::Menu { live, .. } => Some(*live),
            _ => None,
        },
        host: match call {
            Call::Menu { host, .. } => host.as_deref(),
            Call::Hover { host } => Some(host),
            _ => None,
        },
        action: match call {
            Call::CardAction { action, .. } => Some(action),
            _ => None,
        },
        card: match call {
            Call::CardAction { host, .. } => Some(CardJson { host }),
            _ => None,
        },
        iocs: match call {
            Call::Enrich { iocs } if api >= 6 => Some(
                iocs.iter()
                    .map(|(kind, value)| IocJson { kind, value })
                    .collect(),
            ),
            _ => None,
        },
    };
    serde_json::to_vec(&request).unwrap_or_default()
}

/// [`request_fitted_git`] without settings fields and Git repository.
#[cfg(test)]
pub fn request_fitted(call: &Call, api: u32, lang: Lang, channels: Channels) -> Vec<u8> {
    fit(call, api, lang, channels, (None, None), MAX_INPUT)
}

/// [`request_json_git`] in at most [`MAX_INPUT`] bytes: while the request is larger, the largest
/// channel is left out (the screen of a command goes first); once no channel is left, the longer
/// of a command's selection and screen is cut to half (escaping in JSON can double a text). The
/// values of the settings fields and the Git repository are never left out (the settings are at
/// most `settings::MAX_SETTINGS_JSON` bytes, the repository is small).
pub fn request_fitted_git(
    call: &Call,
    api: u32,
    lang: Lang,
    channels: Channels,
    settings: Option<&SettingsJson>,
    git: Option<&PaneGit>,
) -> Vec<u8> {
    fit(call, api, lang, channels, (settings, git), MAX_INPUT)
}

fn fit(
    call: &Call,
    api: u32,
    lang: Lang,
    mut channels: Channels,
    (settings, git): (Option<&SettingsJson>, Option<&PaneGit>),
    limit: usize,
) -> Vec<u8> {
    let mut call = std::borrow::Cow::Borrowed(call);
    loop {
        let request = request_json_git(&call, api, lang, &channels, settings, git);
        if request.len() <= limit {
            return request;
        }
        let largest = channels
            .iter()
            .max_by_key(|(_, value)| value.bytes)
            .map(|(id, _)| id.clone());
        if let Some(id) = largest {
            channels.remove(&id);
            continue;
        }
        match halved(&call) {
            Some(smaller) => call = std::borrow::Cow::Owned(smaller),
            // Nothing left to cut: the runtime refuses the request as too large.
            None => return request,
        }
    }
}

/// `call` with the longer of its selection and screen (as sent: at most [`MAX_SCREEN`] bytes) cut
/// to half; `None` when it is no command with text to cut.
fn halved(call: &Call) -> Option<Call> {
    let Call::Command {
        id,
        context: Some(context),
    } = call
    else {
        return None;
    };
    let half = |text: &str| {
        let text = crate::cleantext::cut_bytes(text, MAX_SCREEN);
        crate::cleantext::cut_bytes(text, text.len() / 2).to_owned()
    };
    let mut context = context.clone();
    let screen = context.screen.len().min(MAX_SCREEN);
    let selection = context
        .selection
        .as_deref()
        .map_or(0, |text| text.len().min(MAX_SCREEN));
    if selection > 0 && selection >= screen {
        context.selection = context.selection.as_deref().map(half);
    } else if screen > 0 {
        context.screen = half(&context.screen);
    } else {
        return None;
    }
    Some(Call::Command {
        id: id.clone(),
        context: Some(context),
    })
}

/// Where a send action types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendTo {
    /// The pane that was active when the command was started.
    Active,
    /// The next pane of that tab (in layout order, wrapping).
    Next,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Send {
        to: SendTo,
        text: String,
        enter: bool,
    },
    Status {
        text: String,
        secs: u32,
    },
    /// Data for the plugin's channel `channel` (its short name; at most `channels::MAX_DATA`
    /// bytes of JSON).
    Publish {
        channel: String,
        data: serde_json::Value,
    },
    /// A notice at the bottom of the window (API 3, no right needed).
    Notice(display::Notice),
    /// The plugin's element in the header, or `None` to take it away (API 3, right `status`).
    Header(Option<display::Header>),
    /// A desktop notification (API 3, right `notify`).
    Notify(display::Desktop),
    /// Show the plugin's own sidebar `id` (API 5; only in the answers to calls the user started:
    /// a palette command or shortcut, a menu entry, a card's button). The app refuses the answer
    /// when the manifest declares no sidebar of that id.
    OpenPanel {
        id: String,
    },
    /// The line at the foot of the plugin's settings page and its colour, or `None` to take it
    /// away (API 5, no right needed: only the plugin's own page shows it).
    SettingsFooter(Option<(String, super::ui::Color)>),
    /// Read the plugin's own sidebar `id` again where it is open (API 5; in any answer that may
    /// show a notice, such as a timer's): a `refresh` event, never started by the user. The app
    /// refuses the answer when the manifest declares no sidebar of that id.
    RefreshPanel {
        id: String,
    },
}

/// A checked answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// `dropped`: entries left out (invalid or over the limit). `extras`: the subtitles and
    /// severity badges of the hosts that have some (API 3; the host source drops them for an
    /// older plugin).
    Hosts {
        hosts: Vec<Host>,
        dropped: usize,
        extras: hosts::extra::Extras,
    },
    Snippets {
        snippets: Vec<Snippet>,
        dropped: usize,
    },
    Rules {
        suggestions: Vec<crate::rules_suggest::Suggestion>,
        dropped: usize,
    },
    Actions(Vec<Action>),
}

/// Why an answer is not used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputError {
    /// The plugin reported an error itself (one line, cut).
    Reported(String),
    /// The answer breaks the format or the limits.
    Invalid(String),
}

impl OutputError {
    pub fn message(&self) -> String {
        match self {
            OutputError::Reported(text) => text.clone(),
            OutputError::Invalid(detail) => fill(
                tr("The plugin gave an invalid answer: {error}"),
                &[("error", detail)],
            ),
        }
    }
}

#[derive(Deserialize)]
struct RawOutput {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    hosts: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    snippets: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    rules: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    actions: Option<Vec<RawAction>>,
}

/// The parts of an answer that tell whether it asks for requests.
#[derive(Deserialize)]
struct RawFetchAnswer {
    #[serde(default)]
    fetch: Option<serde_json::Value>,
    #[serde(default)]
    state: Option<serde_json::Value>,
    #[serde(default)]
    error: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    hosts: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    snippets: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    actions: Option<serde::de::IgnoredAny>,
    // API 3 (an API 2 answer with one of them asks for its requests as before).
    #[serde(default)]
    timers: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    panel: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    file: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    rules: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct RawFetch {
    id: String,
    #[serde(default)]
    method: Option<String>,
    url: String,
    #[serde(default)]
    headers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    secret: RawSecret,
    /// API 3: seconds (any JSON value here, so an API 2 plugin's odd field changes nothing).
    #[serde(default)]
    timeout: Option<serde_json::Value>,
    #[serde(default)]
    connect_timeout: Option<serde_json::Value>,
}

/// A timeout of a request in seconds; anything but a whole number reads as 0 (out of range).
fn secs(value: Option<serde_json::Value>) -> Option<u64> {
    value.map(|value| value.as_u64().unwrap_or(0))
}

/// `secret` of a request: `true` (the `[secret]` token), `false`, or the key of a secret
/// settings field.
#[derive(Deserialize, Default)]
#[serde(untagged)]
enum RawSecret {
    #[default]
    Absent,
    Flag(bool),
    Field(String),
}

/// An answer that asks Patina for requests (API 2): what to fetch, and what the plugin gets back
/// with the responses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetch {
    /// 1 to `net::MAX_FETCHES`, with unique ids; not checked against the servers yet
    /// (`net::plan`).
    pub requests: Vec<RawRequest>,
    /// At most `net::MAX_STATE` bytes.
    pub state: Option<String>,
}

/// Reads an answer as a fetch answer: `None` when it asks for no requests (it is then an
/// ordinary answer for [`parse_output`]). A fetch answer holds nothing else, at most
/// `net::MAX_FETCHES` requests with unique names as ids, and a short `state`; anything else
/// refuses it. Which requests are allowed is `net::plan`'s part.
pub fn parse_fetch(bytes: &[u8], api: u32) -> Result<Option<Fetch>, OutputError> {
    if bytes.len() > max_output(api) {
        return Ok(None);
    }
    let Ok(raw) = serde_json::from_slice::<RawFetchAnswer>(bytes) else {
        return Ok(None);
    };
    // `"fetch": null` reads as no field at all.
    let Some(fetch) = raw.fetch else {
        return Ok(None);
    };
    let api3 = api >= 3
        && (raw.timers.is_some()
            || raw.panel.is_some()
            || raw.file.is_some()
            || raw.rules.is_some());
    if raw.error.is_some()
        || raw.hosts.is_some()
        || raw.snippets.is_some()
        || raw.actions.is_some()
        || api3
    {
        return Err(invalid(
            "an answer that asks for requests may hold nothing else",
        ));
    }
    let list: Vec<RawFetch> = serde_json::from_value(fetch)
        .map_err(|_| invalid("the requests are not in the format of the plugin API"))?;
    if list.is_empty() || list.len() > net::MAX_FETCHES {
        return Err(invalid("an answer may ask for one or two requests"));
    }
    let mut requests: Vec<RawRequest> = Vec::with_capacity(list.len());
    for entry in list {
        if !super::valid_name(&entry.id) || requests.iter().any(|known| known.id == entry.id) {
            return Err(invalid("every request needs its own id"));
        }
        // Which secret field it is (and whether the plugin has it) is `net::plan`'s part.
        let secret = match entry.secret {
            RawSecret::Absent | RawSecret::Flag(false) => SecretRef::None,
            RawSecret::Flag(true) => SecretRef::Main,
            RawSecret::Field(key) if super::valid_name(&key) => SecretRef::Setting(key),
            RawSecret::Field(_) => {
                return Err(invalid(
                    "secret is true, false or the key of a secret settings field",
                ))
            }
        };
        requests.push(RawRequest {
            id: entry.id,
            method: entry.method,
            url: entry.url,
            headers: entry.headers.into_iter().collect(),
            body: entry.body,
            secret,
            timeout: secs(entry.timeout),
            connect_timeout: secs(entry.connect_timeout),
        });
    }
    let state = match raw.state {
        None => None,
        Some(serde_json::Value::String(state)) if state.len() <= net::MAX_STATE => Some(state),
        Some(_) => return Err(invalid("the state is not text of at most 8 KiB")),
    };
    Ok(Some(Fetch { requests, state }))
}

#[derive(Deserialize)]
struct RawHost {
    name: String,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    connect: Option<String>,
    // API 3. Any JSON value, so that an older plugin's entry with a field of the same name in
    // another type still reads as before; a value that is not text is ignored.
    #[serde(default)]
    subtitle: Option<serde_json::Value>,
    #[serde(default)]
    severity: Option<serde_json::Value>,
    #[serde(default)]
    badge: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawSnippet {
    name: String,
    #[serde(default)]
    description: Option<String>,
    text: String,
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    host_lists: Vec<String>,
    #[serde(default)]
    profiles: Vec<String>,
    #[serde(default)]
    local: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
enum RawAction {
    Send(RawSend),
    Status(RawStatus),
    Publish(RawPublish),
    Notice(display::RawNotice),
    Header(Option<display::RawHeader>),
    Notify(display::RawNotify),
    /// API 5.
    #[serde(rename = "open_panel")]
    OpenPanel(RawOpenPanel),
    #[serde(rename = "settings_footer")]
    SettingsFooter(Option<display::RawFooter>),
    #[serde(rename = "refresh_panel")]
    RefreshPanel(RawOpenPanel),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOpenPanel {
    id: String,
}

impl RawAction {
    /// Whether the action is one of API 5 (an older plugin's answer with it is refused as
    /// before).
    fn api5(&self) -> bool {
        matches!(
            self,
            RawAction::OpenPanel(_) | RawAction::SettingsFooter(_) | RawAction::RefreshPanel(_)
        )
    }

    /// Whether the action is one of API 3 (an older plugin's answer with it is refused as
    /// before: it is no action of its API).
    fn api3(&self) -> bool {
        matches!(
            self,
            RawAction::Notice(_) | RawAction::Header(_) | RawAction::Notify(_)
        )
    }
}

#[derive(Deserialize)]
struct RawPublish {
    channel: String,
    data: serde_json::Value,
}

#[derive(Deserialize)]
struct RawSend {
    to: String,
    text: String,
    #[serde(default)]
    enter: bool,
}

#[derive(Deserialize)]
struct RawStatus {
    text: String,
    #[serde(default)]
    secs: Option<u32>,
}

/// Whether `text` may be typed into a pane: not empty, at most `MAX_SEND` bytes, no control
/// characters except line break and tab, nothing that reorders or hides text.
pub fn send_text_ok(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_SEND
        && !text.chars().any(|c| {
            (c.is_control() && c != '\n' && c != '\t') || crate::cleantext::is_invisible_format(c)
        })
}

pub(super) fn invalid(what: &'static str) -> OutputError {
    OutputError::Invalid(tr(what).to_owned())
}

/// Checks the answer of plugin `plugin` (its name; `label`: its title, for host sources; `api`:
/// its manifest API) to `call`, for a plugin that may read the screen.
pub fn parse_output(
    call: &Call,
    bytes: &[u8],
    plugin: &str,
    label: &str,
    api: u32,
) -> Result<Output, OutputError> {
    parse_output_with(call, bytes, plugin, label, api, true)
}

/// [`parse_output`]; `screen`: the plugin may read the screen. Without that right a command of
/// an API 4 plugin (also after its requests) may publish too: what the user asked for by hand
/// cannot hold what a pane shows.
pub fn parse_output_with(
    call: &Call,
    bytes: &[u8],
    plugin: &str,
    label: &str,
    api: u32,
    screen: bool,
) -> Result<Output, OutputError> {
    let manual = api >= 4
        && !screen
        && matches!(
            call,
            Call::Command { context: None, .. }
                | Call::Fetched {
                    origin: FetchFor::Command,
                    ..
                }
        );
    if bytes.len() > max_output(api) {
        return Err(invalid("the answer is too large"));
    }
    let raw: RawOutput = serde_json::from_slice(bytes)
        .map_err(|_| invalid("the answer is not valid JSON of the plugin API"))?;
    if let Some(error) = raw.error {
        let text = super::shown(&error, 120);
        return Err(OutputError::Reported(if text.is_empty() {
            tr("The plugin reported an error.").to_owned()
        } else {
            text
        }));
    }
    match call {
        Call::Hosts => Ok(hosts_of(raw.hosts.unwrap_or_default(), plugin, label)),
        Call::Snippets => Ok(snippets_of(raw.snippets.unwrap_or_default())),
        Call::Rules => {
            let (suggestions, dropped) =
                crate::rules_suggest::parse_all(raw.rules.unwrap_or_default(), plugin);
            Ok(Output::Rules {
                suggestions,
                dropped,
            })
        }
        // A sidebar's answer is read by `ui::parse_answer`; here it holds no actions.
        Call::Panel { .. }
        | Call::Command { .. }
        | Call::Status
        | Call::Refresh
        | Call::Fetched { .. }
        | Call::RuleEvent(_)
        | Call::Timer { .. }
        | Call::Start
        | Call::Menu { .. }
        | Call::Hover { .. }
        | Call::CardAction { .. }
        | Call::Enrich { .. } => {
            let raw_actions = raw.actions.unwrap_or_default();
            if raw_actions.len()
                > if api >= 3 {
                    MAX_ACTIONS_V3
                } else {
                    MAX_ACTIONS
                }
            {
                return Err(invalid("too many actions"));
            }
            if api < 3 && raw_actions.iter().any(RawAction::api3)
                || api < 5 && raw_actions.iter().any(RawAction::api5)
            {
                return Err(invalid("the answer is not valid JSON of the plugin API"));
            }
            let mut actions = Vec::with_capacity(raw_actions.len());
            for action in raw_actions {
                actions.push(match action {
                    RawAction::Notice(notice) => {
                        Action::Notice(display::notice(notice).map_err(invalid)?)
                    }
                    RawAction::Header(header) => {
                        Action::Header(display::header(header, api).map_err(invalid)?)
                    }
                    RawAction::Notify(notify) => {
                        Action::Notify(display::desktop(notify).map_err(invalid)?)
                    }
                    RawAction::OpenPanel(panel) => {
                        // Only where the user asked: a background answer never opens a sidebar.
                        if !call.may_send() {
                            return Err(invalid(
                                "only an answer the user started may open a sidebar",
                            ));
                        }
                        if !super::valid_name(&panel.id) {
                            return Err(invalid("the id is not a valid name"));
                        }
                        Action::OpenPanel { id: panel.id }
                    }
                    RawAction::RefreshPanel(panel) => {
                        if !super::valid_name(&panel.id) {
                            return Err(invalid("the id is not a valid name"));
                        }
                        Action::RefreshPanel { id: panel.id }
                    }
                    RawAction::SettingsFooter(footer) => Action::SettingsFooter(
                        footer.map(display::footer).transpose().map_err(invalid)?,
                    ),
                    RawAction::Send(send) => {
                        // Background calls never type anything.
                        if !call.may_send() {
                            return Err(invalid("a status call may not send text"));
                        }
                        let to = match send.to.as_str() {
                            "active" => SendTo::Active,
                            "next" => SendTo::Next,
                            _ => return Err(invalid("unknown target of a send action")),
                        };
                        if !send_text_ok(&send.text) {
                            return Err(invalid(
                                "the text to send is empty, too long or holds control characters",
                            ));
                        }
                        Action::Send {
                            to,
                            text: send.text,
                            enter: send.enter,
                        }
                    }
                    RawAction::Status(status) => {
                        let text = super::shown(&status.text, MAX_STATUS_CHARS);
                        if text.is_empty() {
                            return Err(invalid("an empty status hint"));
                        }
                        let secs = status
                            .secs
                            .unwrap_or(DEFAULT_STATUS_SECS)
                            .clamp(*STATUS_SECS.start(), *STATUS_SECS.end());
                        Action::Status { text, secs }
                    }
                    RawAction::Publish(publish) => {
                        // What a command answers may come from the screen.
                        if !(call.may_publish() || manual) {
                            return Err(invalid("a command may not publish"));
                        }
                        if !super::valid_name(&publish.channel) {
                            return Err(invalid("the name of a channel is not valid"));
                        }
                        let bytes =
                            serde_json::to_vec(&publish.data).map_or(usize::MAX, |json| json.len());
                        if bytes > channels::MAX_DATA {
                            return Err(invalid("the data of a channel is larger than 16 KiB"));
                        }
                        Action::Publish {
                            channel: publish.channel,
                            data: publish.data,
                        }
                    }
                });
            }
            Ok(Output::Actions(actions))
        }
    }
}

fn hosts_of(raw: Vec<serde_json::Value>, plugin: &str, label: &str) -> Output {
    let total = raw.len();
    let mut hosts: Vec<Host> = Vec::new();
    let mut extras = hosts::extra::Extras::new();
    for value in raw {
        if hosts.len() == MAX_HOSTS {
            break;
        }
        let Ok(entry) = serde_json::from_value::<RawHost>(value) else {
            continue;
        };
        let Some(connect) = entry
            .connect
            .as_deref()
            .map_or(Some(Connect::Ssh), Connect::from_id)
            // Plugin hosts connect with ssh or tsh only (the other ids are Patina's own).
            .filter(|connect| matches!(connect, Connect::Ssh | Connect::Tsh))
        else {
            continue;
        };
        if !hosts::validate_host(&entry.name)
            || entry
                .user
                .as_deref()
                .is_some_and(|user| !hosts::validate_user(user))
        {
            continue;
        }
        let host = Host {
            name: entry.name,
            user: entry.user,
            source: SourceId::Other {
                id: source_id(plugin),
                label: label.to_owned(),
            },
            connect,
        };
        if !hosts.contains(&host) {
            if let Some(extra) = host_extra(&entry.subtitle, &entry.severity, &entry.badge) {
                extras.insert(host.clone(), extra);
            }
            hosts.push(host);
        }
    }
    let dropped = total - hosts.len();
    Output::Hosts {
        hosts,
        dropped,
        extras,
    }
}

/// The extras of a host entry (API 3): texts are cleaned and cut, an unknown severity counts
/// as none, a field that is not text is ignored. Never refuses the host.
fn host_extra(
    subtitle: &Option<serde_json::Value>,
    severity: &Option<serde_json::Value>,
    badge: &Option<serde_json::Value>,
) -> Option<hosts::extra::Extra> {
    fn text(value: &Option<serde_json::Value>) -> Option<&str> {
        value.as_ref()?.as_str()
    }
    let severity = text(severity)
        .and_then(hosts::extra::Severity::from_id)
        .unwrap_or_default();
    hosts::extra::Extra::new(text(subtitle), severity, text(badge))
}

/// The host source id of a plugin.
pub fn source_id(plugin: &str) -> String {
    format!("plugin:{plugin}")
}

fn snippets_of(raw: Vec<serde_json::Value>) -> Output {
    let total = raw.len();
    let mut list: Vec<Snippet> = Vec::new();
    for value in raw {
        if list.len() == MAX_SNIPPETS {
            break;
        }
        let Ok(entry) = serde_json::from_value::<RawSnippet>(value) else {
            continue;
        };
        let Some(name) = snippets::sanitize_name(&entry.name) else {
            continue;
        };
        if list
            .iter()
            .any(|known| known.name.to_lowercase() == name.to_lowercase())
        {
            continue;
        }
        let text = snippets::clean_text(&entry.text);
        if text.chars().any(crate::cleantext::is_invisible_format)
            || snippets::check_text(&text).is_err()
        {
            continue;
        }
        let scope = Scope {
            hosts: entry.hosts,
            host_lists: entry.host_lists,
            profiles: entry.profiles,
            local: entry.local,
        };
        if scope.check().is_err() {
            continue;
        }
        list.push(Snippet {
            name,
            description: snippets::sanitize_description(entry.description.as_deref().unwrap_or("")),
            text,
            // A plugin's snippet never presses Enter by itself.
            enter: false,
            scope,
        });
    }
    let dropped = total - list.len();
    Output::Snippets {
        snippets: list,
        dropped,
    }
}

/// The SDK's copy of the characters a send may not hold (examples/plugins/sdk), checked below.
#[cfg(test)]
#[path = "../../examples/plugins/sdk/src/hidden.rs"]
mod sdk_hidden;

/// The SDK's copy of the icon names (examples/plugins/sdk), checked below.
#[cfg(test)]
#[path = "../../examples/plugins/sdk/src/display.rs"]
#[allow(dead_code, reason = "only the icon names are compared")]
mod sdk_display;

/// What the SDK's `display.rs` names of its `panel` module (only a colour of a counter).
#[cfg(test)]
mod panel {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
    pub struct Color;
}

/// The SDK's copy of the limits (examples/plugins/sdk), checked below.
#[cfg(test)]
#[path = "../../examples/plugins/sdk/src/limits.rs"]
pub(super) mod sdk_limits;

#[cfg(test)]
mod tests {
    use super::*;

    /// A plugin built with the SDK cleans its text with the SDK's set; if that set missed a
    /// character Patina refuses, the whole answer would be refused and the plugin suspended.
    #[test]
    fn menu_and_hover_calls_carry_only_what_their_kind_hands_over() {
        use super::super::extend::On;
        let json = |call: &Call| -> serde_json::Value {
            serde_json::from_slice(&request_json(call, 4, Lang::En)).unwrap()
        };
        let menu = |on, selection: Option<&str>, host: Option<&str>| Call::Menu {
            id: "look-up".into(),
            on,
            live: true,
            selection: selection.map(str::to_owned),
            host: host.map(str::to_owned),
        };
        let pane = json(&menu(On::Pane, None, None));
        assert_eq!(pane["call"], "menu");
        assert_eq!(pane["menu"], "look-up");
        assert_eq!(pane["on"], "pane");
        assert_eq!(pane["live"], true);
        for key in ["selection", "host", "screen", "pane"] {
            assert!(pane.get(key).is_none(), "{key}");
        }
        let selection = json(&menu(On::Selection, Some("error 42"), None));
        assert_eq!(selection["selection"], "error 42");
        assert!(selection.get("host").is_none());
        let host = json(&menu(On::Host, None, Some("web01")));
        assert_eq!(host["host"], "web01");
        assert!(host.get("selection").is_none());
        let hover = json(&Call::Hover {
            host: "web01".into(),
        });
        assert_eq!(hover["call"], "hover");
        assert_eq!(hover["host"], "web01");
        assert!(hover.get("live").is_none() && hover.get("menu").is_none());
        // Neither makes requests; a menu answer may type (a command's rules), a hover one not.
        assert_eq!(menu(On::Pane, None, None).fetch_origin(), None);
        assert!(menu(On::Pane, None, None).may_send() && !menu(On::Pane, None, None).may_publish());
        assert!(!Call::Hover { host: "x".into() }.may_send());
    }

    #[test]
    fn an_enrich_call_carries_only_the_chosen_values() {
        let call = Call::Enrich {
            iocs: vec![
                ("ipv4", "192.0.2.1".into()),
                ("domain", "evil.example.com".into()),
            ],
        };
        let json: serde_json::Value =
            serde_json::from_slice(&request_json(&call, 6, Lang::En)).unwrap();
        assert_eq!(json["call"], "enrich");
        assert_eq!(
            json["iocs"],
            serde_json::json!([
                {"type": "ipv4", "value": "192.0.2.1"},
                {"type": "domain", "value": "evil.example.com"}
            ])
        );
        for key in ["screen", "selection", "pane", "host", "menu", "card"] {
            assert!(json.get(key).is_none(), "{key}");
        }
        // It may fetch (from the approved servers), never type or publish.
        assert_eq!(call.fetch_origin(), Some(FetchFor::Enrich));
        assert!(!call.may_send() && !call.may_publish());
        let fetched = Call::Fetched {
            origin: FetchFor::Enrich,
            command: None,
            state: Some("s".into()),
            responses: Vec::new(),
        };
        assert!(!fetched.may_send() && !fetched.may_publish());
        let json: serde_json::Value =
            serde_json::from_slice(&request_json(&fetched, 6, Lang::En)).unwrap();
        assert_eq!(json["for"], "enrich");
        // An older API never gets the values (no API 5 plugin is ever asked).
        let old: serde_json::Value =
            serde_json::from_slice(&request_json(&call, 5, Lang::En)).unwrap();
        assert!(old.get("iocs").is_none());
    }

    #[test]
    fn a_card_action_call_names_the_button_and_the_card() {
        let call = Call::CardAction {
            action: "connect".into(),
            host: "web01".into(),
        };
        let json: serde_json::Value =
            serde_json::from_slice(&request_json(&call, 5, Lang::En)).unwrap();
        assert_eq!(json["call"], "card_action");
        assert_eq!(json["action"], "connect");
        assert_eq!(json["card"], serde_json::json!({"host": "web01"}));
        assert!(json.get("host").is_none() && json.get("screen").is_none());
        // The user's own click: like a command's answer, it may type, never publish or fetch.
        assert!(call.may_send() && !call.may_publish());
        assert_eq!(call.fetch_origin(), None);
    }

    #[test]
    fn api5_actions_open_panels_only_where_the_user_started_and_set_the_footer() {
        let parse =
            |call: &Call, json: &str, api: u32| parse_output(call, json.as_bytes(), "p", "P", api);
        let command = Call::Command {
            id: "show".into(),
            context: None,
        };
        let card = Call::CardAction {
            action: "a".into(),
            host: "h".into(),
        };
        let open = r#"{"actions":[{"open_panel":{"id":"alarms"}}]}"#;
        for call in [&command, &card] {
            assert_eq!(
                parse(call, open, 5),
                Ok(Output::Actions(vec![Action::OpenPanel {
                    id: "alarms".into()
                }]))
            );
        }
        for background in [
            Call::Status,
            Call::Refresh,
            Call::Start,
            Call::Timer { name: "t".into() },
        ] {
            assert!(parse(&background, open, 5).is_err(), "{background:?}");
        }
        for broken in [
            r#"{"actions":[{"open_panel":{"id":"../x"}}]}"#,
            r#"{"actions":[{"open_panel":{"id":"a","extra":1}}]}"#,
            r#"{"actions":[{"open_panel":"alarms"}]}"#,
        ] {
            assert!(parse(&command, broken, 5).is_err(), "{broken}");
        }
        let footer = r#"{"actions":[{"settings_footer":{"text":"ok","color":"success"}},{"settings_footer":null}]}"#;
        assert_eq!(
            parse(&Call::Status, footer, 5),
            Ok(Output::Actions(vec![
                Action::SettingsFooter(Some(("ok".into(), super::super::ui::Color::Success))),
                Action::SettingsFooter(None),
            ]))
        );
        // API 4 (and older) answers with them are refused as before, with the same words.
        let unknown = invalid("the answer is not valid JSON of the plugin API");
        for api in [2, 3, 4] {
            assert_eq!(parse(&command, open, api), Err(unknown.clone()), "{api}");
            assert_eq!(
                parse(&Call::Status, footer, api),
                Err(unknown.clone()),
                "{api}"
            );
        }
    }

    #[test]
    fn the_sdk_removes_exactly_the_characters_a_send_may_not_hold() {
        for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
            assert_eq!(
                sdk_hidden::hidden(c),
                crate::cleantext::is_invisible_format(c),
                "U+{:04X}",
                c as u32
            );
        }
    }

    #[test]
    fn the_sdk_knows_the_icons() {
        assert_eq!(sdk_display::ICONS, display::ICONS);
    }

    /// A plugin built with the SDK keeps to the SDK's limits: they must be this version's.
    #[test]
    fn the_sdk_knows_the_limits_of_this_version() {
        use super::sdk_limits as sdk;
        assert_eq!(sdk::MAX_ACTIONS, MAX_ACTIONS);
        assert_eq!(sdk::MAX_ACTIONS_V3, MAX_ACTIONS_V3);
        assert_eq!(sdk::MAX_SEND, MAX_SEND);
        assert_eq!(sdk::MAX_HOSTS, MAX_HOSTS);
        assert_eq!(sdk::MAX_SNIPPETS, MAX_SNIPPETS);
        assert_eq!(
            sdk::MAX_RULE_SUGGESTIONS,
            crate::rules_suggest::MAX_SUGGESTIONS
        );
        assert_eq!(sdk::MAX_STATUS_CHARS, MAX_STATUS_CHARS);
        assert_eq!(sdk::MAX_OUTPUT, MAX_OUTPUT);
        assert_eq!(sdk::MAX_INPUT, MAX_INPUT);
        assert_eq!(sdk::MAX_FETCHES, net::MAX_FETCHES);
        assert_eq!(sdk::MAX_ROUNDS, net::MAX_ROUNDS);
        assert_eq!(sdk::MAX_REQUESTS_PER_MINUTE, net::RATE_MAX);
        assert_eq!(net::RATE_WINDOW, std::time::Duration::from_secs(60));
        assert_eq!(sdk::MAX_URL, net::MAX_URL);
        assert_eq!(sdk::MAX_REQUEST_BODY, net::MAX_REQUEST_BODY);
        assert_eq!(sdk::MAX_HEADERS, net::MAX_HEADERS);
        assert_eq!(sdk::MAX_BODY, net::MAX_BODY);
        assert_eq!(sdk::MAX_BODY_V3, (net::DEFAULT_RESPONSE_MIB as usize) << 20);
        assert_eq!(sdk::MAX_RESPONSE_MIB, *net::RESPONSE_MIB.end());
        assert_eq!(
            u64::from(sdk::MIN_TIMEOUT_SECS)..=u64::from(sdk::MAX_TIMEOUT_SECS),
            net::TIMEOUT_SECS
        );
        assert_eq!(sdk::MAX_STATE, net::MAX_STATE);
        assert_eq!(sdk::MAX_CHANNEL_DATA, channels::MAX_DATA);
        assert_eq!(sdk::MAX_STORE, super::super::store::MAX_TOTAL);
        assert_eq!(sdk::MAX_STORE_KEY, super::super::store::MAX_KEY);
        assert_eq!(sdk::STORE_ENTRY_COST, super::super::store::ENTRY_COST);
        assert_eq!(sdk::PUBLISH_SECONDS, channels::PUBLISH_WINDOW.as_secs());
        assert_eq!(sdk::MAX_FILE, super::super::file::MAX_FILE);
        assert_eq!(sdk::MAX_FILE_STATE, super::super::file::MAX_STATE);
        assert_eq!(sdk::MAX_NOTICE_CHARS, display::MAX_NOTICE_CHARS);
        assert_eq!(sdk::MAX_LABEL_CHARS, display::MAX_LABEL_CHARS);
        assert_eq!(sdk::MAX_HEADER_CHARS, display::MAX_HEADER_CHARS);
        assert_eq!(sdk::MAX_TIP_CHARS, display::MAX_TIP_CHARS);
        assert_eq!(sdk::MAX_NOTIFY_TITLE, display::MAX_NOTIFY_TITLE);
        assert_eq!(sdk::MAX_NOTIFY_BODY, display::MAX_NOTIFY_BODY);
        // API 5: counters, the settings footer, the buttons of a card.
        assert_eq!(sdk::MAX_COUNTERS_V5, display::MAX_COUNTERS_V5);
        assert_eq!(sdk_display::MAX_COUNTERS_V5, display::MAX_COUNTERS_V5);
        assert_eq!(sdk_display::MAX_COUNTERS, display::MAX_COUNTERS);
        assert_eq!(sdk::MAX_SETTINGS_FOOTER, display::MAX_FOOTER_CHARS);
        assert_eq!(
            sdk::MAX_CARD_ACTIONS,
            super::super::extend::MAX_CARD_ACTIONS
        );
        assert_eq!(
            sdk::MAX_CARD_ACTION_LABEL,
            super::super::extend::MAX_CARD_ACTION_LABEL
        );
        // API 6: IOC enrichment.
        assert_eq!(sdk::MAX_ENRICH_VALUES, super::super::enrich::MAX_VALUES);
        assert_eq!(sdk::MAX_ENRICH_TEXT, super::super::enrich::MAX_TEXT);
        assert_eq!(
            crate::plugin_display::ITEM_CHARS,
            48,
            "the SDK's documentation says so"
        );
        assert_eq!(sdk::MAX_OUTPUT_V3, MAX_OUTPUT_V3);
        assert_eq!(sdk::MAX_REQUESTS_PER_MINUTE_V3, net::RATE_MAX_V3);
        assert_eq!(sdk::MAX_TIMERS, super::super::timer::MAX_TIMERS);
        assert_eq!(sdk::MIN_TIMER_SECS, *super::super::timer::SECS.start());
        assert_eq!(sdk::MAX_TIMER_SECS, *super::super::timer::SECS.end());
    }

    #[test]
    fn api_three_answers_may_hold_many_actions_api_one_and_two_four() {
        let answer = |n: usize| {
            let action = r#"{"status":{"text":"seen"}}"#;
            format!(r#"{{"actions":[{}]}}"#, vec![action; n].join(","))
        };
        for api in [1, 2] {
            let ok = parse_output(&Call::Status, answer(MAX_ACTIONS).as_bytes(), "d", "D", api);
            assert!(ok.is_ok(), "api {api}");
            assert_eq!(
                parse_output(
                    &Call::Status,
                    answer(MAX_ACTIONS + 1).as_bytes(),
                    "d",
                    "D",
                    api
                ),
                Err(invalid("too many actions"))
            );
        }
        let most = answer(MAX_ACTIONS_V3);
        assert!(parse_output(&Call::Status, most.as_bytes(), "d", "D", 3).is_ok());
        assert_eq!(
            parse_output(
                &Call::Status,
                answer(MAX_ACTIONS_V3 + 1).as_bytes(),
                "d",
                "D",
                3
            ),
            Err(invalid("too many actions"))
        );
    }

    #[test]
    fn api_three_answers_may_be_large_api_one_and_two_stay_small() {
        let pad = |len: usize| {
            let mut answer = br#"{"actions":[],"pad":""#.to_vec();
            answer.resize(len - 2, b'x');
            answer.extend_from_slice(b"\"}");
            answer
        };
        let small = pad(MAX_OUTPUT);
        let over = pad(MAX_OUTPUT + 1);
        for api in [1, 2, 3] {
            assert!(parse_output(&Call::Status, &small, "demo", "Demo", api).is_ok());
        }
        for api in [1, 2] {
            assert_eq!(
                parse_output(&Call::Status, &over, "demo", "Demo", api),
                Err(invalid("the answer is too large"))
            );
            // Too large to be a fetch answer: it goes to `parse_output`, which refuses it.
            assert_eq!(parse_fetch(&over, api), Ok(None));
        }
        let big = pad(MAX_OUTPUT_V3);
        assert!(parse_output(&Call::Status, &big, "demo", "Demo", 3).is_ok());
        assert!(parse_output(&Call::Status, &pad(MAX_OUTPUT_V3 + 1), "demo", "Demo", 3).is_err());
        assert_eq!(max_output(2), MAX_OUTPUT);
    }

    fn parse(call: &Call, json: &str) -> Result<Output, OutputError> {
        parse_output(call, json.as_bytes(), "demo", "Demo", 2)
    }

    fn parse3(call: &Call, json: &str) -> Result<Output, OutputError> {
        parse_output(call, json.as_bytes(), "demo", "Demo", 3)
    }

    fn command() -> Call {
        Call::Command {
            id: "x".into(),
            context: None,
        }
    }

    #[test]
    fn requests_carry_only_what_the_call_needs() {
        let hosts: serde_json::Value =
            serde_json::from_slice(&request_json(&Call::Hosts, 1, Lang::De)).unwrap();
        assert_eq!(
            hosts,
            serde_json::json!({"api": 1, "call": "hosts", "lang": "de"})
        );
        let plain: serde_json::Value =
            serde_json::from_slice(&request_json(&command(), 1, Lang::En)).unwrap();
        assert_eq!(
            plain,
            serde_json::json!({"api": 1, "call": "command", "lang": "en", "command": "x"})
        );
        let screen = format!("{}é", "a".repeat(MAX_SCREEN - 1));
        let call = Call::Command {
            id: "x".into(),
            context: Some(Context {
                screen,
                selection: None,
                live: true,
                host: Some("db1".into()),
            }),
        };
        let json: serde_json::Value =
            serde_json::from_slice(&request_json(&call, 2, Lang::En)).unwrap();
        assert_eq!(json["api"], 2, "the plugin's own API");
        assert_eq!(
            json["pane"],
            serde_json::json!({"live": true, "host": "db1"})
        );
        assert_eq!(json["selection"], serde_json::Value::Null);
        assert_eq!(
            json["screen"].as_str().unwrap().len(),
            MAX_SCREEN - 1,
            "cut at a character boundary"
        );
    }

    fn rule_event() -> Call {
        Call::RuleEvent(Box::new(RuleEvent {
            rule: "disk".into(),
            trigger: "output",
            host: Some("web-01".into()),
            exit: Some(1),
            command: Some("df -h".into()),
            values: [("g1".to_owned(), "/var".to_owned())].into(),
            ..RuleEvent::default()
        }))
    }

    #[test]
    fn a_rule_event_request_carries_the_event() {
        let json: serde_json::Value =
            serde_json::from_slice(&request_json(&rule_event(), 2, Lang::En)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "api": 2, "call": "rule_event", "lang": "en",
                "rule_event": {
                    "rule": "disk", "trigger": "output", "host": "web-01", "live": false,
                    "exit": 1, "command": "df -h", "values": {"g1": "/var"}
                }
            })
        );
        let channel = Call::RuleEvent(Box::new(RuleEvent {
            rule: "feed".into(),
            trigger: "channel",
            channel: Some("mon.alerts".into()),
            data: Some(std::sync::Arc::new(serde_json::json!({"level": "crit"}))),
            ..RuleEvent::default()
        }));
        let json: serde_json::Value =
            serde_json::from_slice(&request_json(&channel, 2, Lang::En)).unwrap();
        assert_eq!(
            json["rule_event"],
            serde_json::json!({
                "rule": "feed", "trigger": "channel", "live": false,
                "channel": "mon.alerts", "data": {"level": "crit"}
            })
        );
    }

    #[test]
    fn a_rule_event_answer_may_only_show_a_hint() {
        let call = rule_event();
        assert!(call.fetch_origin().is_none());
        assert!(parse(
            &call,
            r#"{"actions":[{"send":{"to":"active","text":"ls"}}]}"#
        )
        .is_err());
        assert!(parse(
            &call,
            r#"{"actions":[{"publish":{"channel":"x","data":1}}]}"#
        )
        .is_err());
        assert!(matches!(
            parse(&call, r#"{"actions":[{"status":{"text":"seen"}}]}"#),
            Ok(Output::Actions(actions)) if actions.len() == 1
        ));
    }

    #[test]
    fn hosts_are_validated_and_counted() {
        let json = r#"{"hosts":[
            {"name":"db1.example.com","user":"admin"},
            {"name":"web","connect":"tsh"},
            {"name":"-oProxyCommand=x"},
            {"name":"a b"},
            {"name":"ok","user":"-l"},
            {"name":"x","connect":"telnet"},
            {"nom":"x"},
            {"name":"web","connect":"tsh"}
        ]}"#;
        let Ok(Output::Hosts { hosts, dropped, .. }) = parse(&Call::Hosts, json) else {
            panic!()
        };
        assert_eq!(hosts.len(), 2);
        assert_eq!(dropped, 6);
        assert_eq!(hosts[0].target(), "admin@db1.example.com");
        assert_eq!(hosts[1].connect, Connect::Tsh);
        assert_eq!(
            hosts[0].source,
            SourceId::Other {
                id: "plugin:demo".into(),
                label: "Demo".into()
            }
        );
        let many = format!(
            "{{\"hosts\":[{}]}}",
            (0..MAX_HOSTS + 5)
                .map(|i| format!("{{\"name\":\"h{i}\"}}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        let Ok(Output::Hosts { hosts, dropped, .. }) = parse(&Call::Hosts, &many) else {
            panic!()
        };
        assert_eq!((hosts.len(), dropped), (MAX_HOSTS, 5));
    }

    #[test]
    fn host_entries_may_carry_a_subtitle_and_a_severity_badge() {
        use crate::hosts::extra::Severity;
        let json = r#"{"hosts":[
            {"name":"alarm1","subtitle":"3 open alarms \u00b7 last 10:42","severity":"critical","badge":"2 crit"},
            {"name":"alarm2","subtitle":"line\nbreak\u202e","severity":"loud","badge":"x"},
            {"name":"alarm3","subtitle":5,"severity":["info"],"badge":{}},
            {"name":"alarm4","severity":"info"},
            {"name":"alarm5","subtitle":"","severity":"none","badge":"dropped"},
            {"name":"bad host","subtitle":"never"},
            {"name":"alarm1","subtitle":"second"}
        ]}"#;
        let Ok(Output::Hosts {
            hosts,
            dropped,
            extras,
        }) = parse(&Call::Hosts, json)
        else {
            panic!()
        };
        // Odd extras never cost a host.
        assert_eq!((hosts.len(), dropped), (5, 2));
        let extra = |name: &str| extras.get(hosts.iter().find(|h| h.name == name).unwrap());
        let first = extra("alarm1").unwrap();
        assert_eq!(
            first.subtitle.as_deref(),
            Some("3 open alarms · last 10:42")
        );
        assert_eq!(
            (first.severity, first.badge().as_deref()),
            (Severity::Critical, Some("2 crit"))
        );
        // An unknown severity is none, so its label goes too.
        let second = extra("alarm2").unwrap();
        assert_eq!(second.subtitle.as_deref(), Some("line break"));
        assert_eq!(
            (second.severity, second.label.as_deref()),
            (Severity::None, None)
        );
        assert_eq!(extra("alarm3"), None);
        assert_eq!(extra("alarm4").unwrap().severity, Severity::Info);
        assert_eq!(extra("alarm5"), None);
        assert_eq!(extras.len(), 3);
    }

    #[test]
    fn snippets_never_press_enter_and_keep_the_limits() {
        let json = r#"{"snippets":[
            {"name":"Uptime","text":"uptime","enter":true,"hosts":["web*"]},
            {"name":"uptime","text":"again"},
            {"name":"Bidi","text":"rm \u202e-rf"},
            {"name":"Empty","text":"   "},
            {"name":"Scope","text":"x","hosts":["a b"]},
            {"name":"\u0007","text":"x"},
            {"name":"Esc","text":"ls\u001b[31m\r\n","description":"line\nbreak"}
        ]}"#;
        let Ok(Output::Snippets { snippets, dropped }) = parse(&Call::Snippets, json) else {
            panic!()
        };
        assert_eq!(dropped, 5);
        assert_eq!(snippets[0].name, "Uptime");
        assert!(!snippets[0].enter);
        assert_eq!(snippets[0].scope.hosts, vec!["web*".to_owned()]);
        assert_eq!(
            snippets[1].text, "ls[31m\n",
            "control characters are removed"
        );
        assert_eq!(snippets[1].description, "line break");
    }

    #[test]
    fn actions_are_checked() {
        let json = r#"{"actions":[
            {"send":{"to":"next","text":"ls -l\n","enter":true}},
            {"status":{"text":"Done\nnow","secs":9999}}
        ]}"#;
        assert_eq!(
            parse(&command(), json),
            Ok(Output::Actions(vec![
                Action::Send {
                    to: SendTo::Next,
                    text: "ls -l\n".into(),
                    enter: true
                },
                Action::Status {
                    text: "Done now".into(),
                    secs: 300
                },
            ]))
        );
        assert_eq!(parse(&command(), "{}"), Ok(Output::Actions(Vec::new())));
        let refused = [
            r#"{"actions":[{"send":{"to":"all","text":"x"}}]}"#,
            r#"{"actions":[{"send":{"to":"active","text":"\u001b]52;c;x\u0007"}}]}"#,
            r#"{"actions":[{"send":{"to":"active","text":"a\rb"}}]}"#,
            r#"{"actions":[{"send":{"to":"active","text":""}}]}"#,
            r#"{"actions":[{"send":{"to":"active","text":"\u2066x"}}]}"#,
            r#"{"actions":[{"open":{"url":"https://x"}}]}"#,
            r#"{"actions":[{"send":{"to":"active","text":"x"},"status":{"text":"y"}}]}"#,
            r#"{"actions":[{"status":{"text":"  "}}]}"#,
            r#"{"actions":[{"status":{"text":"a"}},{"status":{"text":"a"}},{"status":{"text":"a"}},{"status":{"text":"a"}},{"status":{"text":"a"}}]}"#,
            "not json",
            r#"{"actions":5}"#,
        ];
        for json in refused {
            assert!(
                matches!(parse(&command(), json), Err(OutputError::Invalid(_))),
                "{json}"
            );
        }
        let long = format!(
            r#"{{"actions":[{{"send":{{"to":"active","text":"{}"}}}}]}}"#,
            "x".repeat(MAX_SEND + 1)
        );
        assert!(parse(&command(), &long).is_err());
    }

    #[test]
    fn a_status_call_may_only_set_the_hint() {
        assert!(parse(&Call::Status, r#"{"actions":[{"status":{"text":"ok"}}]}"#).is_ok());
        assert!(parse(
            &Call::Status,
            r#"{"actions":[{"send":{"to":"active","text":"x"}}]}"#
        )
        .is_err());
    }

    #[test]
    fn a_refresh_call_may_not_send_text_but_a_command_after_its_requests_may() {
        let send = r#"{"actions":[{"send":{"to":"active","text":"x"}}]}"#;
        let hint = r#"{"actions":[{"status":{"text":"ok"}}]}"#;
        assert!(parse(&Call::Refresh, hint).is_ok());
        assert!(parse(&Call::Refresh, send).is_err());
        let fetched = |origin| Call::Fetched {
            origin,
            command: None,
            state: None,
            responses: Vec::new(),
        };
        assert!(parse(&fetched(FetchFor::Command), send).is_ok());
        assert!(parse(&fetched(FetchFor::Status), send).is_err());
        assert!(parse(&fetched(FetchFor::Refresh), send).is_err());
        assert!(parse(&fetched(FetchFor::Refresh), hint).is_ok());
        // Calls that cannot fetch ignore the field.
        let hosts = r#"{"fetch":[{"id":"a","url":"https://a.example/"}]}"#;
        assert_eq!(
            parse(&Call::Hosts, hosts),
            Ok(Output::Hosts {
                hosts: Vec::new(),
                dropped: 0,
                extras: Default::default(),
            })
        );
    }

    #[test]
    fn api_3_answers_may_show_notices_a_header_element_and_desktop_notifications() {
        let json = r#"{"actions":[
            {"notice":{"text":"3 new alarms","level":"warning","secs":10,"action":{"label":"Show","command":"show"}}},
            {"header":{"text":"3 alarms","icon":"bell","level":"error","click":{"panel":"alarms"}}},
            {"notify":{"title":"Alarm","body":"Rack 4"}},
            {"header":null}
        ]}"#;
        for call in [
            command(),
            Call::Status,
            Call::Refresh,
            Call::RuleEvent(Box::default()),
        ] {
            let Ok(Output::Actions(actions)) = parse3(&call, json) else {
                panic!("refused for {call:?}");
            };
            assert_eq!(actions.len(), 4);
            assert!(matches!(&actions[0], Action::Notice(n) if n.secs == 10
                && n.action == Some(("Show".into(), display::Click::Command("show".into())))));
            assert!(matches!(&actions[1], Action::Header(Some(h)) if h.icon == Some("bell")));
            assert!(matches!(&actions[2], Action::Notify(d) if d.title == "Alarm"));
            assert_eq!(actions[3], Action::Header(None));
        }
        for bad in [
            r#"{"actions":[{"notice":{"text":""}}]}"#,
            r#"{"actions":[{"notice":{"text":"x","level":"loud"}}]}"#,
            r#"{"actions":[{"header":{"icon":"unknown"}}]}"#,
            r#"{"actions":[{"notify":{"title":""}}]}"#,
            r#"{"actions":[{"notice":5}]}"#,
        ] {
            assert!(
                matches!(parse3(&command(), bad), Err(OutputError::Invalid(_))),
                "{bad}"
            );
        }
    }

    /// API 1 and 2 plugins get exactly the answers of before: the new actions are no actions of
    /// their API (refused whole, with the same message).
    #[test]
    fn older_plugins_keep_their_answers() {
        for json in [
            r#"{"actions":[{"notice":{"text":"x"}}]}"#,
            r#"{"actions":[{"header":{"text":"x"}}]}"#,
            r#"{"actions":[{"header":null}]}"#,
            r#"{"actions":[{"status":{"text":"x"}},{"notify":{"title":"x"}}]}"#,
        ] {
            for api in [1, 2] {
                assert_eq!(
                    parse_output(&command(), json.as_bytes(), "demo", "Demo", api),
                    Err(OutputError::Invalid(
                        tr("the answer is not valid JSON of the plugin API").to_owned()
                    )),
                    "{json}"
                );
            }
        }
    }

    #[test]
    fn settings_go_into_every_request_of_an_api_2_plugin() {
        let settings: SettingsJson = serde_json::json!({"path": "/x", "count": 2, "on": true,
            "hosts": ["a", "b"]})
        .as_object()
        .unwrap()
        .clone();
        let json = |call: &Call, api: u32, settings: Option<&SettingsJson>| -> serde_json::Value {
            serde_json::from_slice(&request_json_git(
                call,
                api,
                Lang::En,
                &Channels::new(),
                settings,
                None,
            ))
            .unwrap()
        };
        let fetched = Call::Fetched {
            origin: FetchFor::Refresh,
            command: None,
            state: None,
            responses: Vec::new(),
        };
        for call in [Call::Status, Call::Refresh, Call::Hosts, fetched] {
            assert_eq!(json(&call, 2, Some(&settings))["settings"]["count"], 2);
            assert!(json(&call, 2, None).get("settings").is_none());
            assert!(json(&call, 1, Some(&settings)).get("settings").is_none());
        }
        let empty = SettingsJson::new();
        assert!(json(&Call::Status, 2, Some(&empty))
            .get("settings")
            .is_none());
        // Fitting never drops them.
        let fitted: serde_json::Value = serde_json::from_slice(&request_fitted_git(
            &Call::Status,
            2,
            Lang::En,
            Channels::new(),
            Some(&settings),
            None,
        ))
        .unwrap();
        assert_eq!(fitted["settings"]["hosts"][1], "b");
    }

    #[test]
    fn the_pane_git_goes_only_into_command_status_and_refresh_calls_of_api_2() {
        let info = crate::git_info::GitInfo {
            branch: Some("work".into()),
            upstream: Some("origin/feature/x".into()),
            remote_branch: Some("feature/x".into()),
            remote: crate::git_info::parse_remote("https://me:secret@github.com/owner/repo.git"),
            changed: 3,
            ..Default::default()
        };
        let git = PaneGit::of(&info);
        let json = |call: &Call, api: u32| -> serde_json::Value {
            serde_json::from_slice(&request_fitted_git(
                call,
                api,
                Lang::En,
                Channels::new(),
                None,
                Some(&git),
            ))
            .unwrap()
        };
        let want = serde_json::json!({"branch": "work", "upstream": "feature/x",
            "remote": {"host": "github.com", "path": "owner/repo"}});
        for call in [Call::Status, Call::Refresh, command()] {
            assert_eq!(json(&call, 2)["git"], want, "{call:?}");
            assert!(json(&call, 1).get("git").is_none());
        }
        let fetched = Call::Fetched {
            origin: FetchFor::Status,
            command: None,
            state: None,
            responses: Vec::new(),
        };
        for call in [Call::Hosts, Call::Snippets, Call::Rules, fetched] {
            assert!(json(&call, 2).get("git").is_none(), "{call:?}");
        }
        // Never the password of the remote's address; without an upstream no upstream name.
        assert!(!String::from_utf8(request_json_git(
            &Call::Status,
            2,
            Lang::En,
            &Channels::new(),
            None,
            Some(&git)
        ))
        .unwrap()
        .contains("secret"));
        let alone = PaneGit::of(&crate::git_info::GitInfo {
            upstream: None,
            ..info
        });
        assert_eq!(alone.upstream, None);
        assert_eq!(
            serde_json::to_value(PaneGit::default()).unwrap(),
            serde_json::json!({})
        );
    }

    #[test]
    fn fetch_answers_are_read_and_checked() {
        let answer = r#"{"fetch":[
            {"id":"alarms","url":"https://alarms.example.com/a?x=1",
             "headers":{"Accept":"application/json"},"secret":true},
            {"id":"post","method":"post","url":"https://alarms.example.com/b","body":"{}"}
        ],"state":"page 2","unknown":1}"#;
        let fetch = parse_fetch(answer.as_bytes(), 2).unwrap().unwrap();
        assert_eq!(fetch.state.as_deref(), Some("page 2"));
        assert_eq!(
            fetch.requests[0],
            RawRequest {
                id: "alarms".into(),
                method: None,
                url: "https://alarms.example.com/a?x=1".into(),
                headers: vec![("Accept".into(), "application/json".into())],
                body: None,
                secret: SecretRef::Main,
                timeout: None,
                connect_timeout: None,
            }
        );
        assert_eq!(fetch.requests[1].method.as_deref(), Some("post"));
        assert_eq!(fetch.requests[1].secret, SecretRef::None);
        let field = r#"{"fetch":[{"id":"a","url":"https://a.example/","secret":"ticket-token"},
            {"id":"b","url":"https://a.example/","secret":false}]}"#;
        let fetch = parse_fetch(field.as_bytes(), 2).unwrap().unwrap();
        assert_eq!(
            fetch.requests[0].secret,
            SecretRef::Setting("ticket-token".into())
        );
        assert_eq!(fetch.requests[1].secret, SecretRef::None);
        // Ordinary answers (and what parse_output refuses anyway) ask for nothing.
        for plain in [
            r#"{"actions":[]}"#,
            r#"{"fetch":null,"actions":[]}"#,
            "{}",
            "not json",
            r#"{"hosts":5}"#,
        ] {
            assert_eq!(parse_fetch(plain.as_bytes(), 2), Ok(None), "{plain}");
        }
        let request = r#"{"id":"a","url":"https://a.example/"}"#;
        let long_state = format!(
            r#"{{"fetch":[{request}],"state":"{}"}}"#,
            "s".repeat(net::MAX_STATE + 1)
        );
        for bad in [
            format!(r#"{{"fetch":[{request}],"actions":[]}}"#),
            format!(r#"{{"fetch":[{request}],"error":"x"}}"#),
            format!(r#"{{"fetch":[{request}],"hosts":[]}}"#),
            format!(r#"{{"fetch":[{request}],"snippets":[]}}"#),
            r#"{"fetch":[]}"#.to_owned(),
            r#"{"fetch":5}"#.to_owned(),
            format!(r#"{{"fetch":[{request},{request}]}}"#),
            r#"{"fetch":[{"id":"a","url":"x"},{"id":"b","url":"x"},{"id":"c","url":"x"}]}"#
                .to_owned(),
            r#"{"fetch":[{"id":"Not A Name","url":"https://a.example/"}]}"#.to_owned(),
            r#"{"fetch":[{"id":"a"}]}"#.to_owned(),
            r#"{"fetch":[{"id":"a","url":"https://a.example/","headers":{"x-a":1}}]}"#.to_owned(),
            r#"{"fetch":[{"id":"a","url":"https://a.example/","secret":"Yes!"}]}"#.to_owned(),
            r#"{"fetch":[{"id":"a","url":"https://a.example/","secret":5}]}"#.to_owned(),
            format!(r#"{{"fetch":[{request}],"state":7}}"#),
            long_state,
        ] {
            assert!(
                matches!(parse_fetch(bad.as_bytes(), 2), Err(OutputError::Invalid(_))),
                "{bad}"
            );
        }
        // API 3: neither the members it adds nor `rules` stand next to `fetch`; an API 2 answer
        // with them asks for its requests as before.
        for field in ["timers", "panel", "file", "rules"] {
            let answer = format!(r#"{{"fetch":[{request}],"{field}":[]}}"#);
            assert!(
                matches!(
                    parse_fetch(answer.as_bytes(), 3),
                    Err(OutputError::Invalid(_))
                ),
                "{answer}"
            );
            assert!(
                parse_fetch(answer.as_bytes(), 2).unwrap().is_some(),
                "{answer}"
            );
        }
    }

    #[test]
    fn a_fetched_call_carries_the_responses_and_the_state() {
        let call = Call::Fetched {
            origin: FetchFor::Refresh,
            command: None,
            state: Some("page 2".into()),
            responses: vec![
                Response {
                    id: "alarms".into(),
                    result: Ok(Reply {
                        status: 200,
                        content_type: "application/json".into(),
                        location: None,
                        body: "{\"open\":2}".into(),
                    }),
                },
                Response {
                    id: "moved".into(),
                    result: Ok(Reply {
                        status: 302,
                        content_type: String::new(),
                        location: Some("https://alarms.example.com/v2".into()),
                        body: String::new(),
                    }),
                },
                Response {
                    id: "slow".into(),
                    result: Err(FetchError::Timeout),
                },
            ],
        };
        let json: serde_json::Value =
            serde_json::from_slice(&request_json(&call, 2, Lang::En)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "api": 2, "call": "fetched", "for": "refresh", "lang": "en", "state": "page 2",
                "responses": [
                    {"id": "alarms", "status": 200, "type": "application/json",
                     "body": "{\"open\":2}"},
                    {"id": "moved", "status": 302, "type": "",
                     "location": "https://alarms.example.com/v2", "body": ""},
                    {"id": "slow", "error": "timeout"}
                ]
            })
        );
        let command = Call::Fetched {
            origin: FetchFor::Command,
            command: Some("check".into()),
            state: None,
            responses: Vec::new(),
        };
        let json: serde_json::Value =
            serde_json::from_slice(&request_json(&command, 2, Lang::De)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"api": 2, "call": "fetched", "for": "command", "lang": "de",
                "command": "check", "responses": []})
        );
        let refresh: serde_json::Value =
            serde_json::from_slice(&request_json(&Call::Refresh, 2, Lang::En)).unwrap();
        assert_eq!(
            refresh,
            serde_json::json!({"api": 2, "call": "refresh", "lang": "en"})
        );
    }

    #[test]
    fn status_and_refresh_answers_may_publish_and_commands_may_not() {
        let publish = r#"{"actions":[{"publish":{"channel":"alarms","data":{"count":2}}}]}"#;
        let fetched = |origin| Call::Fetched {
            origin,
            command: None,
            state: None,
            responses: Vec::new(),
        };
        let expected = Ok(Output::Actions(vec![Action::Publish {
            channel: "alarms".into(),
            data: serde_json::json!({"count": 2}),
        }]));
        for call in [
            Call::Status,
            Call::Refresh,
            fetched(FetchFor::Status),
            fetched(FetchFor::Refresh),
        ] {
            assert_eq!(parse(&call, publish), expected, "{call:?}");
        }
        for call in [command(), fetched(FetchFor::Command)] {
            assert!(
                matches!(parse(&call, publish), Err(OutputError::Invalid(_))),
                "{call:?}"
            );
            // API 4: a command of a plugin that cannot read the screen may publish; one that
            // can, or an older plugin, may not.
            let with = |api, screen| {
                parse_output_with(&call, publish.as_bytes(), "demo", "Demo", api, screen)
            };
            assert_eq!(with(4, false), expected, "{call:?}");
            assert!(
                with(4, true).is_err() && with(3, false).is_err(),
                "{call:?}"
            );
        }
        let screen = Call::Command {
            id: "go".into(),
            context: Some(Context {
                screen: String::new(),
                selection: None,
                live: false,
                host: None,
            }),
        };
        assert!(parse_output_with(&screen, publish.as_bytes(), "d", "D", 4, false).is_err());
        let big = serde_json::json!({
            "actions": [{"publish": {"channel": "alarms", "data": "x".repeat(channels::MAX_DATA - 1)}}]
        })
        .to_string();
        let fits = big.replace(
            &"x".repeat(channels::MAX_DATA - 1),
            &"x".repeat(channels::MAX_DATA - 2),
        );
        assert!(parse(&Call::Status, &fits).is_ok());
        for bad in [
            big,
            r#"{"actions":[{"publish":{"channel":"feed.alarms","data":1}}]}"#.to_owned(),
            r#"{"actions":[{"publish":{"channel":"","data":1}}]}"#.to_owned(),
            r#"{"actions":[{"publish":{"channel":"alarms"}}]}"#.to_owned(),
        ] {
            assert!(
                matches!(parse(&Call::Status, &bad), Err(OutputError::Invalid(_))),
                "{bad}"
            );
        }
    }

    fn channel(data: serde_json::Value, updated: u64) -> channels::ChannelValue {
        let bytes = serde_json::to_vec(&data).unwrap().len();
        channels::ChannelValue {
            data: std::sync::Arc::new(data),
            updated,
            bytes,
        }
    }

    #[test]
    fn requests_of_api_two_carry_the_channels_but_fetched_calls_do_not() {
        let mut list = Channels::new();
        list.insert(
            "feed.alarms".into(),
            channel(serde_json::json!({"count": 2}), 1_766_500_000),
        );
        let json: serde_json::Value =
            serde_json::from_slice(&request_json_with(&Call::Status, 2, Lang::En, &list)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"api": 2, "call": "status", "lang": "en", "channels": {
                "feed.alarms": {"data": {"count": 2}, "updated": 1_766_500_000u64}
            }})
        );
        // API 1 plugins, fetched calls and empty lists: no field at all.
        let fetched = Call::Fetched {
            origin: FetchFor::Status,
            command: None,
            state: None,
            responses: Vec::new(),
        };
        for (call, api) in [(&Call::Status, 1), (&fetched, 2)] {
            let json: serde_json::Value =
                serde_json::from_slice(&request_json_with(call, api, Lang::En, &list)).unwrap();
            assert!(json.get("channels").is_none(), "{json}");
        }
        assert_eq!(
            request_json_with(&Call::Hosts, 2, Lang::En, &Channels::new()),
            request_json(&Call::Hosts, 2, Lang::En)
        );
    }

    #[test]
    fn a_request_too_large_leaves_out_its_largest_channels() {
        let mut list = Channels::new();
        list.insert(
            "a.big".into(),
            channel(serde_json::json!("x".repeat(500)), 1),
        );
        list.insert("a.small".into(), channel(serde_json::json!(1), 1));
        let all = request_json_with(&Call::Status, 2, Lang::En, &list);
        let fitted = fit(
            &Call::Status,
            2,
            Lang::En,
            list.clone(),
            (None, None),
            all.len() - 1,
        );
        let json: serde_json::Value = serde_json::from_slice(&fitted).unwrap();
        assert!(json["channels"].get("a.big").is_none());
        assert!(json["channels"].get("a.small").is_some());
        let bare = fit(&Call::Status, 2, Lang::En, list.clone(), (None, None), 10);
        assert_eq!(
            bare,
            request_json(&Call::Status, 2, Lang::En),
            "nothing left to drop"
        );
        assert_eq!(request_fitted(&Call::Status, 2, Lang::En, list), all);
    }

    #[test]
    fn a_command_too_large_after_escaping_is_cut_until_it_fits() {
        // Backslashes and quotes take two bytes each in JSON.
        let call = Call::Command {
            id: "go".into(),
            context: Some(Context {
                screen: "\\".repeat(MAX_SCREEN + 10),
                selection: Some("\"".repeat(MAX_SCREEN)),
                live: false,
                host: None,
            }),
        };
        assert!(request_json(&call, 1, Lang::En).len() > MAX_INPUT);
        let fitted = request_fitted(&call, 1, Lang::En, Channels::new());
        assert!(fitted.len() <= MAX_INPUT, "{}", fitted.len());
        let json: serde_json::Value = serde_json::from_slice(&fitted).unwrap();
        let screen = json["screen"].as_str().unwrap();
        let selection = json["selection"].as_str().unwrap();
        // Only what is needed is cut: the selection (as long as the screen) to half.
        assert_eq!(screen, "\\".repeat(MAX_SCREEN));
        assert_eq!(selection, "\"".repeat(MAX_SCREEN / 2));
        // With nothing left to cut, the loop ends.
        let bare = fit(&call, 1, Lang::En, Channels::new(), (None, None), 10);
        let json: serde_json::Value = serde_json::from_slice(&bare).unwrap();
        assert_eq!(json["screen"], "");
        assert_eq!(json["selection"], "");
        // Other calls are never cut.
        assert_eq!(halved(&Call::Status), None);
        assert_eq!(halved(&command()), None);
    }

    #[test]
    fn a_reported_error_is_one_short_line() {
        let err = parse(
            &Call::Hosts,
            &format!(r#"{{"error":"bad\nthing{}"}}"#, "x".repeat(300)),
        )
        .unwrap_err();
        let OutputError::Reported(text) = err else {
            panic!()
        };
        assert!(text.starts_with("bad thing") && text.chars().count() <= 120);
        assert_eq!(
            parse(&Call::Hosts, r#"{"error":"\u0007"}"#),
            Err(OutputError::Reported(
                "The plugin reported an error.".into()
            ))
        );
        assert!(parse(&Call::Hosts, &" ".repeat(MAX_OUTPUT + 1)).is_err());
    }

    /// A plugin gets no secret in the channel data of a rule's event, in the channels a request
    /// carries, or in a server's response: the request is built in one place for all of them.
    #[test]
    fn requests_carry_no_value_of_the_vault_or_the_managers_anywhere() {
        use crate::modules::secrets::vault::{mask, SecretValue};
        mask::tests::publish_values(&["Vault-Pass-77"]);
        mask::learn(&[SecretValue::new(b"Keyring-Pass-88")]);
        let data = std::sync::Arc::new(serde_json::json!({
            "user": "bob",
            "note": "pw is vault-PASS-77",
            "list": ["x", {"Keyring-Pass-88": 1, "ok": "Keyring-Pass-88"}],
            "pin": 123456,
        }));
        mask::tests::publish_values(&["Vault-Pass-77", "123456"]);
        mask::learn(&[SecretValue::new(b"Keyring-Pass-88")]);
        let event = Call::RuleEvent(Box::new(RuleEvent {
            rule: "r".into(),
            trigger: "channel",
            channel: Some("c".into()),
            data: Some(data.clone()),
            ..RuleEvent::default()
        }));
        let fetched = Call::Fetched {
            origin: FetchFor::Command,
            command: Some("x".into()),
            state: None,
            responses: vec![Response {
                id: "1".into(),
                result: Ok(Reply {
                    status: 200,
                    content_type: "text/plain".into(),
                    location: Some("https://a.example/?k=Keyring-Pass-88".into()),
                    body: "echo Vault-Pass-77 and keyring-pass-88".into(),
                }),
            }],
        };
        let mut channels = Channels::new();
        channels.insert("p.c".into(), channel((*data).clone(), 5));
        for call in [&event, &fetched, &Call::Status] {
            let with_channels = if matches!(call, Call::Fetched { .. }) {
                &Channels::new()
            } else {
                &channels
            };
            let request = String::from_utf8(request_json_git(
                call,
                6,
                Lang::En,
                with_channels,
                None,
                None,
            ))
            .unwrap();
            for secret in [
                "Vault-Pass-77",
                "ault-PASS-77",
                "Keyring-Pass-88",
                "eyring-pass-88",
                "123456",
            ] {
                assert!(!request.contains(secret), "{secret} in {request}");
            }
            assert!(
                request.contains("[SECRET]")
                    || matches!(call, Call::Status) && request.contains("[SECRET]"),
                "{request}"
            );
            assert!(!request.is_empty());
        }
        // What is not a secret stays; the original data is not changed.
        let request =
            String::from_utf8(request_json_git(&event, 6, Lang::En, &channels, None, None))
                .unwrap();
        assert!(request.contains("bob"), "{request}");
        assert!(data["note"].as_str().unwrap().contains("vault-PASS-77"));
        mask::publish(None);
        let plain = String::from_utf8(request_json_git(&event, 6, Lang::En, &channels, None, None))
            .unwrap();
        assert!(plain.contains("Keyring-Pass-88") && plain.contains("123456"));
    }
}
