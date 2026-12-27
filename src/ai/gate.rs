// SPDX-License-Identifier: GPL-3.0-or-later
//! The one door every AI request passes before anything touches the network.
//!
//! [`check_and_prepare`] is the only maker of an [`Approved`] request, and the client
//! (`ai::client::execute`) takes nothing else: no request can reach a provider without passing
//! here. Today it enforces the system policy (`[ai] enabled`), the master switch and the
//! approved targets (the provider must be in the settings, approved for its URL as it is now,
//! and that URL must be HTTPS or plain HTTP to this computer), and logs that a request passed.
//!
//! Later features hook in here as well: classification levels (refuse data above what a
//! provider may get, fill in [`Request::level`]) and redaction (rewrite the messages before
//! they leave). They change the request they get and hand it on, or refuse it.

use super::client::ChatMessage;
use super::provider::{check_url, Config, Endpoint, Provider, UrlError};
use crate::i18n::{fill, tr};

/// What a request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A chat: the messages go to the provider, its answer comes back.
    Chat,
    /// The list of the provider's models (nothing of the user's is sent).
    Models,
    /// Documentation (a runbook or a wiki article) written from command blocks the user chose
    /// (see `docs_app.rs`); sent and answered like a chat.
    Docs,
    /// A step of the AI agent (`ai/agent/`): the task, excerpts of the chosen folder's
    /// files and the output of commands the user approved.
    Agent,
}

impl Purpose {
    /// The word in the request log.
    pub fn id(self) -> &'static str {
        match self {
            Purpose::Chat => "chat",
            Purpose::Models => "models",
            Purpose::Docs => "docs",
            Purpose::Agent => "agent",
        }
    }
}

/// A request before the gate.
#[derive(Clone, Debug)]
pub struct Request {
    /// The provider as the caller knows it; the gate checks it against the settings.
    pub provider: Provider,
    pub purpose: Purpose,
    /// What is sent (empty for [`Purpose::Models`]).
    pub messages: Vec<ChatMessage>,
    /// The classification level of what is sent: `None` until levels exist (the log shows "-").
    pub level: Option<String>,
}

impl Request {
    /// A chat with `messages` for `provider`.
    pub fn chat(provider: Provider, messages: Vec<ChatMessage>) -> Request {
        Request {
            provider,
            purpose: Purpose::Chat,
            messages,
            level: None,
        }
    }

    /// The model list of `provider`.
    pub fn models(provider: Provider) -> Request {
        Request {
            provider,
            purpose: Purpose::Models,
            messages: Vec::new(),
            level: None,
        }
    }
}

/// A request that passed the gate (only [`check_and_prepare`] makes one).
#[derive(Clone, Debug)]
pub struct Approved {
    request: Request,
    endpoint: Endpoint,
}

impl Approved {
    pub fn request(&self) -> &Request {
        &self.request
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
}

/// What the gate knows: the policy and the settings as they are now.
#[derive(Clone, Copy, Debug)]
pub struct Context<'a> {
    /// The system policy allows the assistant (`policy::current().ai_allowed()`).
    pub policy_allows: bool,
    /// The system policy allows agent mode (`policy::current().ai_agent_allowed()`).
    pub agent_allowed: bool,
    pub config: &'a Config,
}

/// Why the gate kept a request back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The system policy does not allow the assistant.
    Policy,
    /// The system policy does not allow agent mode.
    AgentPolicy,
    /// The master switch is off.
    Off,
    /// No provider with this id in the settings.
    UnknownProvider,
    /// The provider is not approved for its URL (or the caller's copy is outdated).
    NotApproved,
    /// The URL is not one requests may go to.
    Url(UrlError),
}

impl Refused {
    pub fn message(&self) -> String {
        match self {
            Refused::Policy => tr("The system policy does not allow the AI assistant.").to_owned(),
            Refused::AgentPolicy => {
                tr("The system policy does not allow the AI agent mode.").to_owned()
            }
            Refused::Off => {
                tr("The AI assistant is switched off (Settings → AI assistant).").to_owned()
            }
            Refused::UnknownProvider => {
                tr("This AI provider is no longer in the settings.").to_owned()
            }
            Refused::NotApproved => {
                tr("This AI provider is not approved; approve it in Settings → AI assistant.")
                    .to_owned()
            }
            Refused::Url(error) => fill(tr("Not sent: {reason}"), &[("reason", error.message())]),
        }
    }
}

/// The gate: the request as it may go out, or why it may not. Called on the UI thread, before
/// the work goes to a background thread.
pub fn check_and_prepare(context: &Context<'_>, request: Request) -> Result<Approved, Refused> {
    if !context.policy_allows {
        return Err(Refused::Policy);
    }
    if request.purpose == Purpose::Agent && !context.agent_allowed {
        return Err(Refused::AgentPolicy);
    }
    if !context.config.enabled {
        return Err(Refused::Off);
    }
    let Some(current) = context.config.provider(&request.provider.id) else {
        return Err(Refused::UnknownProvider);
    };
    if current.url != request.provider.url || current.kind != request.provider.kind {
        return Err(Refused::NotApproved);
    }
    let endpoint = check_url(&current.url).map_err(Refused::Url)?;
    if !current.is_approved() {
        return Err(Refused::NotApproved);
    }
    // Never the messages: only that a request passed, and where to.
    log::info!(
        "AI request ({}) to an approved provider passed the gate ({} bytes of messages)",
        request.purpose.id(),
        request
            .messages
            .iter()
            .map(|message| message.content.len())
            .sum::<usize>()
    );
    Ok(Approved { request, endpoint })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::provider::Kind;

    fn config(url: &str, approved: Option<&str>) -> Config {
        Config {
            enabled: true,
            providers: vec![Provider {
                id: "p1".into(),
                name: "Here".into(),
                kind: Kind::Ollama,
                url: url.into(),
                model: "m".into(),
                approved: approved.map(str::to_owned),
            }],
        }
    }

    fn ask(config: &Config, policy_allows: bool) -> Result<Approved, Refused> {
        let context = Context {
            policy_allows,
            agent_allowed: true,
            config,
        };
        let provider = config.providers[0].clone();
        check_and_prepare(&context, Request::chat(provider, Vec::new()))
    }

    #[test]
    fn only_approved_providers_of_an_enabled_assistant_pass() {
        let url = "http://127.0.0.1:11434";
        let approved = config(url, Some(url));
        let passed = ask(&approved, true).expect("approved");
        assert_eq!(passed.endpoint().base, url);
        assert_eq!(passed.request().level, None);
        assert_eq!(ask(&approved, false).unwrap_err(), Refused::Policy);
        let mut off = approved.clone();
        off.enabled = false;
        assert_eq!(ask(&off, true).unwrap_err(), Refused::Off);
        assert_eq!(
            ask(&config(url, None), true).unwrap_err(),
            Refused::NotApproved
        );
        assert_eq!(
            ask(&config(url, Some("http://127.0.0.1:1")), true).unwrap_err(),
            Refused::NotApproved
        );
        let plain = "http://example.org";
        assert_eq!(
            ask(&config(plain, Some(plain)), true).unwrap_err(),
            Refused::Url(UrlError::PlainHttp)
        );
        // A copy of the provider with another URL than the settings have is not trusted.
        let context = Context {
            policy_allows: true,
            agent_allowed: true,
            config: &approved,
        };
        let mut stale = approved.providers[0].clone();
        stale.url = "http://localhost:9".into();
        stale.approved = Some(stale.url.clone());
        assert_eq!(
            check_and_prepare(&context, Request::models(stale.clone())).unwrap_err(),
            Refused::NotApproved
        );
        // Agent steps need the policy's agent mode as well; other requests do not.
        let no_agent = Context {
            agent_allowed: false,
            ..context
        };
        let mut agent = Request::chat(approved.providers[0].clone(), Vec::new());
        agent.purpose = Purpose::Agent;
        assert_eq!(
            check_and_prepare(&no_agent, agent.clone()).unwrap_err(),
            Refused::AgentPolicy
        );
        assert!(check_and_prepare(&context, agent).is_ok());
        assert!(check_and_prepare(
            &no_agent,
            Request::chat(approved.providers[0].clone(), Vec::new())
        )
        .is_ok());
        stale.id = "p9".into();
        assert_eq!(
            check_and_prepare(&context, Request::models(stale)).unwrap_err(),
            Refused::UnknownProvider
        );
    }
}
