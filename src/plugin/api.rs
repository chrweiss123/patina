// SPDX-License-Identifier: GPL-3.0-or-later
//! What Patina sends a plugin and what it accepts back (JSON, API version 1).
//!
//! Requests: `{"api":1,"call":"command"|"hosts"|"snippets"|"status","lang":"en"|"de", …}`; a
//! command call of a plugin with the right to read the screen also carries `pane`, `screen` and
//! `selection`. Answers are checked here, before anything reaches the app: hosts must be valid
//! ssh targets, snippets get the same limits as the user's own (and never press Enter), text to
//! send has no control characters except line breaks and tabs, and there are only a few actions
//! per call. An answer with an unknown action, or a send from a background call, is refused whole.

use serde::{Deserialize, Serialize};

use crate::hosts::{self, Connect, Host, SourceId};
use crate::i18n::{fill, tr, Lang};
use crate::snippet_scope::Scope;
use crate::snippets::{self, Snippet};

/// The most actions one answer may hold.
pub const MAX_ACTIONS: usize = 4;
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
/// The largest answer that is parsed (as `plugin_rt::MAX_OUTPUT`).
pub const MAX_OUTPUT: usize = 256 << 10;

/// What the active pane shows, for a command of a plugin allowed to read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub screen: String,
    pub selection: Option<String>,
    pub live: bool,
    pub host: Option<String>,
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
}

impl Call {
    fn name(&self) -> &'static str {
        match self {
            Call::Command { .. } => "command",
            Call::Hosts => "hosts",
            Call::Snippets => "snippets",
            Call::Status => "status",
        }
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
}

#[derive(Serialize)]
struct PaneInfo<'a> {
    live: bool,
    host: Option<&'a str>,
}

/// `text` cut to at most `max` bytes at a character boundary.
pub fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The request for `call` to a plugin of manifest API `api`, as JSON.
pub fn request_json(call: &Call, api: u32, lang: Lang) -> Vec<u8> {
    let (command, context) = match call {
        Call::Command { id, context } => (Some(id.as_str()), context.as_ref()),
        _ => (None, None),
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
        screen: context.map(|context| cut(&context.screen, MAX_SCREEN)),
        selection: context.map(|context| {
            context
                .selection
                .as_deref()
                .map(|text| cut(text, MAX_SCREEN))
        }),
    };
    serde_json::to_vec(&request).unwrap_or_default()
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
}

/// A checked answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    /// `dropped`: entries left out (invalid or over the limit).
    Hosts {
        hosts: Vec<Host>,
        dropped: usize,
    },
    Snippets {
        snippets: Vec<Snippet>,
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
    actions: Option<Vec<RawAction>>,
}

#[derive(Deserialize)]
struct RawHost {
    name: String,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    connect: Option<String>,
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

fn invalid(what: &'static str) -> OutputError {
    OutputError::Invalid(tr(what).to_owned())
}

/// Checks the answer of plugin `plugin` (its name; `label`: its title, for host sources) to `call`.
pub fn parse_output(
    call: &Call,
    bytes: &[u8],
    plugin: &str,
    label: &str,
) -> Result<Output, OutputError> {
    if bytes.len() > MAX_OUTPUT {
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
        Call::Command { .. } | Call::Status => {
            let raw_actions = raw.actions.unwrap_or_default();
            if raw_actions.len() > MAX_ACTIONS {
                return Err(invalid("too many actions"));
            }
            let mut actions = Vec::with_capacity(raw_actions.len());
            for action in raw_actions {
                actions.push(match action {
                    RawAction::Send(send) => {
                        // Background calls never type anything.
                        if *call == Call::Status {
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
                });
            }
            Ok(Output::Actions(actions))
        }
    }
}

fn hosts_of(raw: Vec<serde_json::Value>, plugin: &str, label: &str) -> Output {
    let total = raw.len();
    let mut hosts: Vec<Host> = Vec::new();
    for value in raw {
        if hosts.len() == MAX_HOSTS {
            break;
        }
        let Ok(entry) = serde_json::from_value::<RawHost>(value) else {
            continue;
        };
        let connect = match entry.connect.as_deref() {
            None | Some("ssh") => Connect::Ssh,
            Some("tsh") => Connect::Tsh,
            Some(_) => continue,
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
            hosts.push(host);
        }
    }
    let dropped = total - hosts.len();
    Output::Hosts { hosts, dropped }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A plugin built with the SDK cleans its text with the SDK's set; if that set missed a
    /// character Patina refuses, the whole answer would be refused and the plugin suspended.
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

    fn parse(call: &Call, json: &str) -> Result<Output, OutputError> {
        parse_output(call, json.as_bytes(), "demo", "Demo")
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
        let Ok(Output::Hosts { hosts, dropped }) = parse(&Call::Hosts, json) else {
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
        let Ok(Output::Hosts { hosts, dropped }) = parse(&Call::Hosts, &many) else {
            panic!()
        };
        assert_eq!((hosts.len(), dropped), (MAX_HOSTS, 5));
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
}
