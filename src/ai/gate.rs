// SPDX-License-Identifier: GPL-3.0-or-later
//! The one door every AI request passes before anything touches the network.
//!
//! [`check_and_prepare`] is the only maker of an [`Approved`] request, and the client
//! (`ai::client::execute`) takes nothing else: no request can reach a provider without passing
//! here. Today it enforces the system policy (`[ai] enabled`), the master switch and the
//! approved targets (the provider must be in the settings, approved for its URL as it is now,
//! and that URL must be HTTPS or plain HTTP to this computer), keeps embeddings (the semantic
//! search) on an Ollama server on this computer, and logs that a request passed.
//!
//! Later features hook in here as well: classification levels (refuse data above what a
//! provider may get, fill in [`Request::level`]) and redaction (rewrite the messages before
//! they leave). They change the request they get and hand it on, or refuse it.

use super::client::{ChatMessage, Role};
use super::provider::{check_url, is_loopback, Config, Endpoint, Kind, Provider, UrlError};
use crate::i18n::{fill, tr};

/// What a request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A chat: the messages go to the provider, its answer comes back.
    Chat,
    /// The list of the provider's models (nothing of the user's is sent).
    Models,
    /// Embeddings for the semantic search: the texts go to the provider, vectors come back.
    /// Only to an Ollama server on this computer (see [`check_and_prepare`]).
    Embed,
}

impl Purpose {
    /// The word in the request log.
    pub fn id(self) -> &'static str {
        match self {
            Purpose::Chat => "chat",
            Purpose::Models => "models",
            Purpose::Embed => "embed",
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

    /// The embeddings of `texts` (one user message each) from `provider`.
    pub fn embed(provider: Provider, texts: Vec<String>) -> Request {
        Request {
            provider,
            purpose: Purpose::Embed,
            messages: texts
                .into_iter()
                .map(|content| ChatMessage {
                    role: Role::User,
                    content,
                })
                .collect(),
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
    pub config: &'a Config,
}

/// Why the gate kept a request back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The system policy does not allow the assistant.
    Policy,
    /// The master switch is off.
    Off,
    /// No provider with this id in the settings.
    UnknownProvider,
    /// The provider is not approved for its URL (or the caller's copy is outdated).
    NotApproved,
    /// The URL is not one requests may go to.
    Url(UrlError),
    /// Embeddings only go to an Ollama server on this computer.
    NotLocal,
}

impl Refused {
    pub fn message(&self) -> String {
        match self {
            Refused::Policy => tr("The system policy does not allow the AI assistant.").to_owned(),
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
            Refused::NotLocal => {
                tr("The semantic search only uses an Ollama server on this computer.").to_owned()
            }
        }
    }
}

/// The gate: the request as it may go out, or why it may not. Called on the UI thread, before
/// the work goes to a background thread.
pub fn check_and_prepare(context: &Context<'_>, request: Request) -> Result<Approved, Refused> {
    if !context.policy_allows {
        return Err(Refused::Policy);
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
    // The texts of the search index (history, evidence logs, case files) never leave this
    // computer.
    if request.purpose == Purpose::Embed
        && (current.kind != Kind::Ollama || !is_loopback(&endpoint.host))
    {
        return Err(Refused::NotLocal);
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
            config: &approved,
        };
        let mut stale = approved.providers[0].clone();
        stale.url = "http://localhost:9".into();
        stale.approved = Some(stale.url.clone());
        assert_eq!(
            check_and_prepare(&context, Request::models(stale.clone())).unwrap_err(),
            Refused::NotApproved
        );
        stale.id = "p9".into();
        assert_eq!(
            check_and_prepare(&context, Request::models(stale)).unwrap_err(),
            Refused::UnknownProvider
        );
    }

    #[test]
    fn embeddings_only_go_to_an_ollama_server_on_this_computer() {
        let embed = |config: &Config| {
            let context = Context {
                policy_allows: true,
                config,
            };
            let request = Request::embed(config.providers[0].clone(), vec!["ls".into()]);
            check_and_prepare(&context, request).map(|approved| approved.request().purpose)
        };
        let local = "http://localhost:11434";
        assert_eq!(embed(&config(local, Some(local))), Ok(Purpose::Embed));
        let remote = "https://ollama.example.org";
        assert_eq!(embed(&config(remote, Some(remote))), Err(Refused::NotLocal));
        let mut openai = config(local, Some(local));
        openai.providers[0].kind = Kind::OpenAi;
        assert_eq!(embed(&openai), Err(Refused::NotLocal));
        // Chats may still go to the approved remote server.
        let remote_config = config(remote, Some(remote));
        assert!(ask(&remote_config, true).is_ok());
    }
}
